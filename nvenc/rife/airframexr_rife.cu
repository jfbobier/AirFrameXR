// airframexr_rife.dll (airframexr_rife.h): RIFE 4.4's fields as a fixed chain of our own CUDA kernels plus CUTLASS's implicit-GEMM convolution
// (BSD-3-Clause, header-only, compiled in). The recipe (what each step reproduces from the model code, the weight layout, the build, the
// checks): docs/NEURAL_RIFE_CUDA.md. The model code this follows: vs-rife's IFNet_HDv3_v4_4.py (MIT); RIFE by hzwer (Practical-RIFE, MIT).
//
// Per block b (scale s = 8, 4, 2, 1; c = 192, 128, 96, 64 channels):
//   kPack       the block's input at 1/s of the frame, NHWC halves (block 0: img0 img1 t; later: both frames warped by the fields so far, t,
//               the mask so far, the flow so far / s): PyTorch's bilinear downscale reads one pixel (s = 1) or the mean of 2x2 (s > 1), so the
//               warp is computed only at those points
//   10 convs    Two stride-2 convolutions then eight stride-1 layers. The latter use E4M3 in blocks 2 and 3.
//   last conv   ConvTranspose2d(c, 5, 4, 2, 1) to 1/2s, as an ordinary 3x3 conv at 1/4s with 4 x 5 outputs, one set of 5 per output-pixel parity
//               (each parity uses 2x2 of the 3x3 taps, the export puts zeros in the others): the 2x2 outputs around each input pixel (fp32 out)
//   Store this small projection. Each later kPack reconstructs the running FP32 fields at its sample points.
// After block 3, kUpAcc expands and sums the four levels once into the caller's full-resolution flow and mask.
#define AFX_RIFE_BUILD
#include "airframexr_rife.h"

#include <cuda_fp16.h>
#include <cuda_fp8.h>
#include <cuda_runtime.h>

#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <cstring>
#include <memory>
#include <vector>

// (this order: the device header uses helpers the kernel header brings)
#include "cutlass/cutlass.h"
#include "cutlass/conv/kernel/default_conv2d_fprop.h"
#include "cutlass/conv/device/implicit_gemm_convolution.h"
#include "cutlass/epilogue/thread/linear_combination.h"
#include "cutlass/epilogue/thread/linear_combination_leaky_relu.h"
#include "cutlass/version.h"

namespace {

// Layout 208 replaces the eight stride-one features in each finer block.
// See quant.cuh for their precision, layout, and epilogue. Other layers use the original recipe.
// ---- the network, hard-coded (RIFE 4.4: IFNet(scale 1, ensemble off)) ----
constexpr int kBlocks = 4, kConvBlock = 8;
constexpr int kC[kBlocks] = {192, 128, 96, 64};   // feature channels
constexpr int kIn[kBlocks] = {7, 12, 12, 12};     // input channels
constexpr int kInPad[kBlocks] = {8, 16, 16, 16};  // padded with zero weights to the tensor cores' access width (8 halves)
constexpr int kScale[kBlocks] = {8, 4, 2, 1};
constexpr float kLeaky = 0.2f;
constexpr int kLast = 24;   // the last conv's outputs: 4 parities x 5 (flow 4, mask 1), padded to a multiple of 8

// Layout 208. FP16 KRSC for the ordinary layers and packed E4M3 for the fine blocks (quant.cuh).
// Each final projection stores 24 FP16 filters and FP32 biases. A payload checksum follows the last bias.
struct FileHeader {
    char magic[8];  // "AFXRIFE1"
    uint32_t version, model, blocks, convblock;
    uint32_t c[4], in[4], inPad[4], scale[4];
    uint64_t payload;
    uint8_t sourceSha256[32];
};
static_assert(sizeof(FileHeader) == 128, "the weight file's header is 128 bytes");

size_t convW(int k, int c) { return (size_t)k * 9 * c * 2; }
size_t blockBytes(int b) {
    const int c = kC[b];
    return convW(c / 2, kInPad[b]) + c + convW(c, c / 2) + 2 * c + kConvBlock * (convW(c, c) + 2 * c) + convW(kLast, c) + kLast * 4;
}

void seterr(char* err, int errlen, const char* fmt, ...) {
    if (!err || errlen <= 0) return;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err, errlen, fmt, ap);
    va_end(ap);
}

// ---- our kernels ----
struct TArr { float v[4]; };

__device__ __forceinline__ float clamp01(float v) { return fminf(fmaxf(v, 0.f), 1.f); }

// grid_sample(mode bilinear, padding border, align_corners True) of one plane at pixel coordinate (x, y); the model clamps the frames to 0..1
__device__ __forceinline__ float sampleBorder(const float* __restrict__ p, int W, int H, float x, float y) {
    x = fminf(fmaxf(x, 0.f), (float)(W - 1));
    y = fminf(fmaxf(y, 0.f), (float)(H - 1));
    const int x0 = (int)x, y0 = (int)y, x1 = min(x0 + 1, W - 1), y1 = min(y0 + 1, H - 1);
    const float fx = x - (float)x0, fy = y - (float)y0;
    const float a = clamp01(__ldg(p + (size_t)y0 * W + x0)), b = clamp01(__ldg(p + (size_t)y0 * W + x1));
    const float c = clamp01(__ldg(p + (size_t)y1 * W + x0)), d = clamp01(__ldg(p + (size_t)y1 * W + x1));
    return (1.f - fy) * ((1.f - fx) * a + fx * b) + fy * ((1.f - fx) * c + fx * d);
}

// The last conv's output (h4 x w4 x 24 floats) is ConvTranspose2d's h2 x w2 x 5 picture with each 2x2 output block stored at its input pixel:
// output (y, x) = tmp[y / 2][x / 2][((y & 1) * 2 + (x & 1)) * 5 + co]. F.interpolate(that, scale_factor=2s, bilinear, align_corners False) at
// the frame's pixels: source (X + 0.5) / 2s - 0.5, clamped at 0; flow x 2s; written for block 0, added after (fp32 here; the model's are fp16).
__device__ __forceinline__ const float* lastAt(const float* tb, int w4, int y, int x) {
    return tb + ((size_t)(y >> 1) * w4 + (x >> 1)) * kLast + ((y & 1) * 2 + (x & 1)) * 5;
}
// Keep coarse predictions in their native 24-channel projection layout.
// All dimensions are padded to multiples of 32. Each scale fits without tails.
static_assert(kBlocks == 4 && kScale[0] == 8 && kScale[1] == 4 && kScale[2] == 2 && kScale[3] == 1,
              "Projection expansion below is specialized for the RIFE 4.4 pyramid");
struct Pyramid { float* level[kBlocks]; };

template<int scale>
__device__ __forceinline__ void expandField(float (&field)[5], const float* __restrict__ tmp,
                                             int X, int Y, int n, int W, int H) {
    constexpr float inv = 1.f / (2 * scale);
    const int w2 = W / (2 * scale), h2 = H / (2 * scale);
    const float sx = fmaxf(((float)X + 0.5f) * inv - 0.5f, 0.f), sy = fmaxf(((float)Y + 0.5f) * inv - 0.5f, 0.f);
    const int x0 = (int)sx, y0 = (int)sy, x1 = x0 + (x0 < w2 - 1 ? 1 : 0), y1 = y0 + (y0 < h2 - 1 ? 1 : 0);
    const float lx = sx - (float)x0, ly = sy - (float)y0;
    const int w4 = w2 / 2;
    const float* tb = tmp + (size_t)n * (h2 / 2) * w4 * kLast;
    const float* p00 = lastAt(tb, w4, y0, x0);
    const float* p01 = lastAt(tb, w4, y0, x1);
    const float* p10 = lastAt(tb, w4, y1, x0);
    const float* p11 = lastAt(tb, w4, y1, x1);
#pragma unroll
    for (int c = 0; c < 5; c++) {
        const float v = (1.f - ly) * ((1.f - lx) * __ldg(p00 + c) + lx * __ldg(p01 + c)) + ly * ((1.f - lx) * __ldg(p10 + c) + lx * __ldg(p11 + c));
        const float q = c < 4 ? v * (2 * scale) : v;
        if constexpr (scale == 8) field[c] = q;
        else field[c] += q;
    }
}

// Use the original block order and interpolation expression. Do not downscale the
// projection before warping: warp at each of the four taps, then average the taps.
template<int count>
__device__ __forceinline__ void predict(float (&field)[5], Pyramid p, int X, int Y, int n, int W, int H) {
    expandField<8>(field, p.level[0], X, Y, n, W, H);
    if constexpr (count >= 2) expandField<4>(field, p.level[1], X, Y, n, W, H);
    if constexpr (count >= 3) expandField<2>(field, p.level[2], X, Y, n, W, H);
    if constexpr (count >= 4) expandField<1>(field, p.level[3], X, Y, n, W, H);
}

__global__ void kUpAcc(Pyramid p, float* __restrict__ flow, float* __restrict__ mask, int W, int H) {
    const int X = blockIdx.x * blockDim.x + threadIdx.x, Y = blockIdx.y * blockDim.y + threadIdx.y, n = blockIdx.z;
    if (X >= W || Y >= H) return;
    const size_t pl = (size_t)W * H, o = (size_t)Y * W + X;
    float field[5];
    predict<kBlocks>(field, p, X, Y, n, W, H);
#pragma unroll
    for (int c = 0; c < 5; c++) {
        float* d = c < 4 ? flow + ((size_t)n * 4 + c) * pl + o : mask + (size_t)n * pl + o;
        *d = field[c];
    }
}

// The block's input: F.interpolate(x, scale_factor=1/s, bilinear, align_corners False) samples at s*x + (s-1)/2: the pixel for s = 1, else the
// midpoint of pixels s*x + s/2 - 1 and s*x + s/2 (both axes), the mean of 2x2. Block 0 (kFirst): img0 img1 t 0. Later: warp(img0, flow.xy),
// warp(img1, flow.zw), t, mask, flow / s, 0 0 0 0.
template <int block>
__global__ void kPack(const float* __restrict__ img0, const float* __restrict__ img1,
                      TArr t, __half* __restrict__ out, int W, int H, int w, int h, Pyramid p) {
    const int x = blockIdx.x * blockDim.x + threadIdx.x, y = blockIdx.y * blockDim.y + threadIdx.y, n = blockIdx.z;
    if (x >= w || y >= h) return;
    constexpr bool kFirst = block == 0;
    constexpr int s = kScale[block], C = kFirst ? 8 : 16;
    const size_t pl = (size_t)W * H;
    const float* a = img0 + (size_t)n * 3 * pl;
    const float* b = img1 + (size_t)n * 3 * pl;
    const int taps = s == 1 ? 1 : 2;
    const int x0 = s == 1 ? x : s * x + s / 2 - 1, y0 = s == 1 ? y : s * y + s / 2 - 1;
    float v[12] = {};
    for (int dy = 0; dy < taps; dy++)
        for (int dx = 0; dx < taps; dx++) {
            const int px = x0 + dx, py = y0 + dy;
            if constexpr (kFirst) {
                const size_t o = (size_t)py * W + px;
#pragma unroll
                for (int c = 0; c < 3; c++) {
                    v[c] += clamp01(__ldg(a + c * pl + o));
                    v[3 + c] += clamp01(__ldg(b + c * pl + o));
                }
            } else {
                float field[5];
                predict<block>(field, p, px, py, n, W, H);
                const float f0 = field[0], f1 = field[1], f2 = field[2], f3 = field[3];
#pragma unroll
                for (int c = 0; c < 3; c++) {
                    v[c] += sampleBorder(a + c * pl, W, H, (float)px + f0, (float)py + f1);
                    v[3 + c] += sampleBorder(b + c * pl, W, H, (float)px + f2, (float)py + f3);
                }
                v[7] += field[4];
                v[8] += f0; v[9] += f1; v[10] += f2; v[11] += f3;
            }
        }
    const float k = 1.f / (float)(taps * taps);
    __align__(16) __half o[C];
#pragma unroll
    for (int c = 0; c < C; c++) {
        float q = 0.f;
        if (c < 6) q = v[c] * k;
        else if (c == 6) q = t.v[n];
        else if (!kFirst && c == 7) q = v[7] * k;
        else if (!kFirst && c < 12) q = v[c] * k / (float)s;
        o[c] = __float2half_rn(q);
    }
    uint4* dst = reinterpret_cast<uint4*>(out + ((size_t)(n * h + y) * w + x) * C);
    dst[0] = reinterpret_cast<const uint4*>(o)[0];
    if (!kFirst) dst[1] = reinterpret_cast<const uint4*>(o)[1];
}

// ---- the convolutions: CUTLASS implicit GEMM, NHWC fp16 in; bias = the C operand broadcast (stride 0), epilogue D = acc + bias,
// then LeakyReLU(0.2) and fp16 out (the 10 convs) or fp32 out as is (the last conv) ----
using Elem = cutlass::half_t;
using Layout = cutlass::layout::TensorNHWC;
template <class Acc>
using EpiLeaky = cutlass::epilogue::thread::LinearCombinationLeakyRelu<Elem, 8, Acc, float, cutlass::epilogue::thread::ScaleType::NoBetaScaling>;
using EpiLinear = cutlass::epilogue::thread::LinearCombination<float, 4, float, float, cutlass::epilogue::thread::ScaleType::NoBetaScaling>;
using cutlass::gemm::GemmShape;
using cutlass::conv::IteratorAlgorithm;
using cutlass::conv::StrideSupport;

template <class Out, class A, class Epi, class TB, class WarpS, int Stages, IteratorAlgorithm Algo, StrideSupport SS>
using ConvOp = cutlass::conv::device::ImplicitGemmConvolution<typename cutlass::conv::kernel::DefaultConv2dFprop<
    Elem, Layout, Elem, Layout, Out, Layout, A, cutlass::arch::OpClassTensorOp, cutlass::arch::Sm80, TB, WarpS, GemmShape<16, 8, 16>, Epi,
    cutlass::gemm::threadblock::GemmIdentityThreadblockSwizzle<>, Stages, cutlass::arch::OpMultiplyAdd, Algo, SS, 8, 8>::Kernel>;

// tiles (docs/NEURAL_RIFE_CUDA.md "Tiles": what was measured). ConvTile: every 3x3 conv but one; ConvFirst: block 3's first conv (16 input
// channels at the full network size; the "few channels" iterator packs several filter taps into one K step instead of padding each tap's 16
// channels to the tile's 32: 150 -> 105 us at 960x1184, slower on the other blocks); ConvLast: the transposed conv's rewrite (24 fp32 outputs)
using ConvFirst = ConvOp<Elem, Elem, EpiLeaky<Elem>, GemmShape<128, 32, 32>, GemmShape<64, 32, 32>, 4, IteratorAlgorithm::kFewChannels, StrideSupport::kStrided>;
template <class Acc>
using ConvTile = ConvOp<Elem, Acc, EpiLeaky<Acc>, GemmShape<64, 64, 32>, GemmShape<32, 32, 32>, 4, IteratorAlgorithm::kOptimized, StrideSupport::kStrided>;
using ConvLast = ConvOp<float, float, EpiLinear, GemmShape<64, 32, 32>, GemmShape<32, 32, 32>, 4, IteratorAlgorithm::kOptimized, StrideSupport::kUnity>;

struct Conv {
    virtual ~Conv() {}
    virtual cutlass::Status run(cudaStream_t s) = 0;
};

template <class Op>
struct ConvT : Conv {
    using Out = typename Op::ElementC;
    Op op;
    cutlass::Status init(const cutlass::conv::Conv2dProblemSize& p, Elem* x, const Elem* w, const Out* bias, Out* y,
                         typename Op::EpilogueOutputOp::Params ep) {
        typename Op::Arguments args(p, {x, Layout::packed(cutlass::Tensor4DCoord(p.N, p.H, p.W, p.C))},
                                    {const_cast<Elem*>(w), Layout::packed(cutlass::Tensor4DCoord(p.K, p.R, p.S, p.C))},
                                    {const_cast<Out*>(bias), Layout::Stride(0)}, {y, Layout::packed(cutlass::Tensor4DCoord(p.N, p.P, p.Q, p.K))}, ep);
        cutlass::Status st = Op::can_implement(args);
        if (st != cutlass::Status::kSuccess) return st;
        return op.initialize(args, nullptr);
    }
    cutlass::Status run(cudaStream_t s) override { return op.run(s); }
};

#include "quant.cuh"

}  // namespace

struct AfxRife {
    int n = 0, W = 0, H = 0;
    char* weights = nullptr;  // device copy of the payload
    __half *x = nullptr, *a = nullptr, *b = nullptr;
    cudaGraphNode_t up = nullptr;
    Pyramid pyr{};  // all four levels share one allocation, owned by level[0]
    struct Block {
        std::vector<std::unique_ptr<Conv>> convs;   // the 10 convs, then the last
        cudaGraphNode_t pack = nullptr;
    } blk[kBlocks];
    cudaGraph_t graph = nullptr;
    cudaGraphExec_t exec = nullptr;
    char info[200] = "";
};

namespace {

// All convolutions touch private, fixed buffers. The four kPack nodes see mapped inputs and time.
// Only the final kUpAcc needs the mapped output addresses.
// Remember those nodes at capture time. Graph enumeration order and CUTLASS's internal launch count do not matter.
enum class Pass { Direct, Capture, Update };

// Deduce the argument types from the kernel signature alone, so e.g. the add flag is passed as an int.
template <class T> struct KernelArg { using type = T; };
template <class... Args>
cudaError_t issue(Pass pass, cudaStream_t stream, cudaGraphExec_t exec, cudaGraphNode_t& node, dim3 grid, dim3 block,
                  void (*func)(Args...), typename KernelArg<Args>::type... args) {
    void* values[] = {&args...};
    if (pass == Pass::Update) {
        cudaKernelNodeParams p{};
        p.func = reinterpret_cast<void*>(func);
        p.gridDim = grid;
        p.blockDim = block;
        p.kernelParams = values;
        return cudaGraphExecKernelNodeSetParams(exec, node, &p);
    }
    cudaError_t e = cudaLaunchKernel(reinterpret_cast<const void*>(func), grid, block, values, 0, stream);
    if (e || pass != Pass::Capture) return e;
    cudaStreamCaptureStatus status;
    const cudaGraphNode_t* deps = nullptr;
    size_t count = 0;
    e = cudaStreamGetCaptureInfo(stream, &status, nullptr, nullptr, &deps, nullptr, &count);
    if (e) return e;
    if (status != cudaStreamCaptureStatusActive || count != 1 || !deps) return cudaErrorInvalidValue;
    node = deps[0];
    return cudaSuccess;
}

cudaError_t submit(AfxRife* r, Pass pass, cudaStream_t st, const float* i0, const float* i1, TArr ta,
                   float* fl, float* mk, char* err, int errlen) {
    for (int b = 0; b < kBlocks; b++) {
        auto& block = r->blk[b];
        const int s = kScale[b], ws = r->W / s, hs = r->H / s;
        const dim3 bp(32, 4), gp((ws + 31) / 32, (hs + 3) / 4, r->n);
        auto pack = b == 0 ? kPack<0> : b == 1 ? kPack<1> : b == 2 ? kPack<2> : kPack<3>;
        cudaError_t e = issue(pass, st, r->exec, block.pack, gp, bp, pack,
                              i0, i1, ta, r->x, r->W, r->H, ws, hs, r->pyr);
        if (e) return e;
        if (pass != Pass::Update) {
            for (auto& conv : block.convs) {
                const cutlass::Status cs = conv->run(st);
                if (cs != cutlass::Status::kSuccess) {
                    const cudaError_t ce = cudaGetLastError();
                    seterr(err, errlen, "afx_rife_run: block %d conv: %s (%s)", b, cutlassGetStatusString(cs), cudaGetErrorString(ce));
                    return ce ? ce : cudaErrorUnknown;
                }
            }
        }
    }
    return issue(pass, st, r->exec, r->up, dim3((r->W + 31) / 32, (r->H + 3) / 4, r->n),
                 dim3(32, 4), kUpAcc, r->pyr, fl, mk, r->W, r->H);
}

// Only record on our own temporary stream, never execute the placeholder arguments. Creation is off the frame path.
// Even a failed capture must be ended. Keep the ordinary launch path available if graphs cannot be instantiated.
void prepareGraph(AfxRife* r) {
    cudaStream_t st = nullptr;
    if (cudaStreamCreateWithFlags(&st, cudaStreamNonBlocking) == cudaSuccess) {
        if (cudaStreamBeginCapture(st, cudaStreamCaptureModeThreadLocal) == cudaSuccess) {
            const cudaError_t record = submit(r, Pass::Capture, st, nullptr, nullptr, {}, nullptr, nullptr, nullptr, 0);
            const cudaError_t end = cudaStreamEndCapture(st, &r->graph);
            if (!record && !end && r->graph) {
                cudaGraphExec_t exec = nullptr;
                if (cudaGraphInstantiate(&exec, r->graph, 0) == cudaSuccess) r->exec = exec;
            }
        }
        cudaStreamDestroy(st);
    }
    if (!r->exec) {
        if (r->graph) cudaGraphDestroy(r->graph);
        r->graph = nullptr;
        cudaGetLastError();  // clear the optional capture's error before the direct path
    }
}

}  // namespace

extern "C" {

AFX_RIFE_API int afx_rife_abi(void) { return AFX_RIFE_ABI; }

AFX_RIFE_API void afx_rife_destroy(AfxRife* r) {
    if (!r) return;
    if (r->exec) cudaGraphExecDestroy(r->exec);
    if (r->graph) cudaGraphDestroy(r->graph);
    for (auto& bl : r->blk) bl.convs.clear();
    cudaFree(r->weights);
    cudaFree(r->x);
    cudaFree(r->a);
    cudaFree(r->b);
    cudaFree(r->pyr.level[0]);
    delete r;
}

AFX_RIFE_API AfxRife* afx_rife_create(const wchar_t* path, int n, int w, int h, char* err, int errlen) {
    if (n < 1 || n > 4 || w < 32 || h < 32 || w % 32 || h % 32) {
        seterr(err, errlen, "afx_rife: size %d x %dx%d (1..4 images, multiples of 32)", n, w, h);
        return nullptr;
    }
    int dev = 0, major = 0, minor = 0;
    cudaError_t e = cudaGetDevice(&dev);
    if (!e) e = cudaDeviceGetAttribute(&major, cudaDevAttrComputeCapabilityMajor, dev);
    if (!e) e = cudaDeviceGetAttribute(&minor, cudaDevAttrComputeCapabilityMinor, dev);
    if (e) {
        seterr(err, errlen, "afx_rife: no CUDA device (%s)", cudaGetErrorString(e));
        return nullptr;
    }
    const bool supported = (major == 8 && minor == 9) || (major == 12 && minor == 0);
    const char* need = "sm_89 or sm_120 (GeForce RTX 40/50)";
    if (!supported) {
        seterr(err,errlen,"afx_rife %s: compute capability %d.%d, requires %s",kMode,major,minor,need);
        return nullptr;
    }
    if ((uint64_t)n*w*h > (1ull<<28)) {
        seterr(err,errlen,"afx_rife: image dimensions exceed the kernel limit");
        return nullptr;
    }

    // the weights
    FILE* f = _wfopen(path, L"rb");
    if (!f) {
        seterr(err, errlen, "afx_rife: cannot open the weight file");
        return nullptr;
    }
    FileHeader hd{};
    size_t expect = 4;
    for (int b = 0; b < kBlocks; b++) expect += qBytes(b);
    bool okh = fread(&hd, sizeof hd, 1, f) == 1 && !memcmp(hd.magic, "AFXRIFE1", 8) && hd.version == kWeightLayout && hd.model == 44 && hd.blocks == kBlocks &&
               hd.convblock == kConvBlock && hd.payload == expect;
    for (int b = 0; okh && b < kBlocks; b++)
        okh = hd.c[b] == (uint32_t)kC[b] && hd.in[b] == (uint32_t)kIn[b] && hd.inPad[b] == (uint32_t)kInPad[b] && hd.scale[b] == (uint32_t)kScale[b];
    if (!okh) {
        fclose(f);
        seterr(err, errlen, "afx_rife: expected RIFE 4.4 layout %d for %s",kWeightLayout,kMode);
        return nullptr;
    }
    std::vector<char> host(expect);
    const bool okr = fread(host.data(), 1, expect, f) == expect && fgetc(f) == EOF;
    fclose(f);
    if (!okr) {
        seterr(err, errlen, "afx_rife: the weight file is truncated or too long");
        return nullptr;
    }

    uint32_t hash=2166136261u,expected=0;
    for(size_t i=0;i<expect-4;++i) hash=(hash^uint8_t(host[i]))*16777619u;
    memcpy(&expected,host.data()+expect-4,4);
    if(hash!=expected) { seterr(err,errlen,"afx_rife: invalid payload checksum"); return nullptr; }
    std::unique_ptr<AfxRife, void (*)(AfxRife*)> r(new AfxRife, afx_rife_destroy);
    r->n = n; r->W = w; r->H = h;
    size_t offsets[kBlocks];
    size_t xs = 0, as = 0, bs = 0, ts = 0;  // elements
    for (int b = 0; b < kBlocks; b++) {
        const size_t s = kScale[b], c = kC[b], p0 = (size_t)n * (h / s) * (w / s);
        xs = std::max(xs, p0 * kInPad[b]);
        as = std::max(as, std::max(p0 / 4 * (c / 2), p0 / 16 * c));
        bs = std::max(bs, p0 / 16 * c);
        offsets[b] = ts;
        ts += p0 / 16 * kLast;
    }
    e = cudaMalloc(&r->weights, expect);
    if (!e) e = cudaMemcpy(r->weights, host.data(), expect, cudaMemcpyHostToDevice);
    if (!e) e = cudaMalloc(&r->x, xs * 2);
    if (!e) e = cudaMalloc(&r->a, as * 2);
    if (!e) e = cudaMalloc(&r->b, bs * 2);
    if (!e) e = cudaMalloc(&r->pyr.level[0], ts * sizeof(float));
    if (e) {
        seterr(err, errlen, "afx_rife: GPU memory (%s)", cudaGetErrorString(e));
        return nullptr;
    }

    for (int b = 1; b < kBlocks; ++b) r->pyr.level[b] = r->pyr.level[0] + offsets[b];
    // Each projection stays live until the last warp and final field reconstruction.
    char* p = r->weights;
    auto take = [&p](size_t bytes) { char* q = p; p += bytes; return q; };
    for (int b = 0; b < kBlocks; b++) {
        const int s = kScale[b], c = kC[b], hs = h / s, ws = w / s;
        struct L { int H, W, C, K, stride; Elem *in, *out; } ls[2 + kConvBlock];
        ls[0] = {hs, ws, kInPad[b], c / 2, 2, (Elem*)r->x, (Elem*)r->a};
        ls[1] = {hs / 2, ws / 2, c / 2, c, 2, (Elem*)r->a, (Elem*)r->b};
        for (int k = 0; k < kConvBlock; k++)
            ls[2 + k] = {hs / 4, ws / 4, c, c, 1, (Elem*)(k % 2 ? r->a : r->b), (Elem*)(k % 2 ? r->b : r->a)};
        for (const L& l : ls) {
            if(b>=2 && l.stride==1) {
                const int layer=int(&l-ls)-2;
                const char* data=take(qData(c));
                const char* sf=take(qMeta(c));
                const char* bias=take(c*2);
                std::unique_ptr<Conv> q;
                if(b==2) q=std::make_unique<QLayer<96>>(l.W,l.H,n,layer,l.in,l.out,r->x,data,sf,bias);
                else q=std::make_unique<QLayer<64>>(l.W,l.H,n,layer,l.in,l.out,r->x,data,sf,bias);
                r->blk[b].convs.push_back(std::move(q));
                continue;
            }
            const Elem* wgt = (const Elem*)take(convW(l.K, l.C));
            const Elem* bias = (const Elem*)take((size_t)l.K * 2);
            const int P = l.H / l.stride, Q = l.W / l.stride;
            cutlass::conv::Conv2dProblemSize pb(n, l.H, l.W, l.C, l.K, 3, 3, P, Q, 1, 1, l.stride, l.stride, 1, 1,
                                                cutlass::conv::Mode::kCrossCorrelation);
            std::unique_ptr<Conv> conv;
            cutlass::Status st;
            if (&l == ls && b == 3) {
                auto c0 = std::make_unique<ConvT<ConvFirst>>();
                st = c0->init(pb, l.in, wgt, bias, l.out, {1.f, 1.f, kLeaky});
                conv = std::move(c0);
            } else if (b >= 2) {
                // Preserve the coarse motion estimate. Only the two finer blocks accumulate features in half.
                auto c2 = std::make_unique<ConvT<ConvTile<Elem>>>();
                st = c2->init(pb, l.in, wgt, bias, l.out, {1.f, 1.f, kLeaky});
                conv = std::move(c2);
            } else {
                auto c1 = std::make_unique<ConvT<ConvTile<float>>>();
                st = c1->init(pb, l.in, wgt, bias, l.out, {1.f, 1.f, kLeaky});
                conv = std::move(c1);
            }
            if (st != cutlass::Status::kSuccess) {
                seterr(err, errlen, "afx_rife: block %d conv %dx%dx%d -> %d stride %d: %s", b, l.W, l.H, l.C, l.K, l.stride, cutlassGetStatusString(st));
                return nullptr;
            }
            r->blk[b].convs.push_back(std::move(conv));
        }
        {   // the last conv: B -> tmp (fp32)
            const Elem* wgt = (const Elem*)take(convW(kLast, c));
            const float* bias = (const float*)take((size_t)kLast * 4);
            cutlass::conv::Conv2dProblemSize pb(n, hs / 4, ws / 4, c, kLast, 3, 3, hs / 4, ws / 4, 1, 1, 1, 1, 1, 1, cutlass::conv::Mode::kCrossCorrelation);
            auto conv = std::make_unique<ConvT<ConvLast>>();
            const cutlass::Status st = conv->init(pb, (Elem*)r->b, wgt, bias, r->pyr.level[b], {1.f, 1.f});
            if (st != cutlass::Status::kSuccess) {
                seterr(err, errlen, "afx_rife: block %d last conv: %s", b, cutlassGetStatusString(st));
                return nullptr;
            }
            r->blk[b].convs.push_back(std::move(conv));
        }
    }
    if(p-r->weights!=expect-4) { seterr(err,errlen,"afx_rife: internal layout mismatch"); return nullptr; }
    prepareGraph(r.get());
    cudaDeviceProp pr{};
    cudaGetDeviceProperties(&pr, dev);
    snprintf(r->info, sizeof r->info, "RIFE 4.4 (CUDA + CUTLASS %d.%d.%d, %s pyramid, %s), %d x %dx%d, %s sm_%d%d",
             CUTLASS_MAJOR, CUTLASS_MINOR, CUTLASS_PATCH, kMode, r->exec ? "graph" : "direct", n, w, h, pr.name, major, minor);
    return r.release();
}

AFX_RIFE_API const char* afx_rife_info(AfxRife* r) { return r ? r->info : ""; }

AFX_RIFE_API int afx_rife_run(AfxRife* r, uint64_t img0, uint64_t img1, const float* t, uint64_t flow, uint64_t mask, void* stream, char* err,
                              int errlen) {
    if (!r || !img0 || !img1 || !t || !flow || !mask) {
        seterr(err, errlen, "afx_rife_run: missing argument");
        return 1;
    }
    cudaStream_t st = (cudaStream_t)stream;
    TArr ta{};
    for (int k = 0; k < r->n; k++) ta.v[k] = t[k];
    const float *i0 = (const float*)img0, *i1 = (const float*)img1;
    float *fl = (float*)flow, *mk = (float*)mask;
    // A caller capturing its own graph needs the actual launches with this call's arguments.
    cudaStreamCaptureStatus status = cudaStreamCaptureStatusNone;
    cudaError_t e = cudaSuccess;
    if (r->exec && st && st != cudaStreamLegacy) e = cudaStreamIsCapturing(st, &status);
    if (!e && r->exec && status == cudaStreamCaptureStatusNone) {
        e = submit(r, Pass::Update, st, i0, i1, ta, fl, mk, nullptr, 0);
        if (!e) {
            e = cudaGraphLaunch(r->exec, st);
            if (!e) return 0;
            // Do not retry a launch that might already have submitted work.
        } else if (e == cudaErrorInvalidValue || e == cudaErrorNotSupported) {
            // Updating nodes enqueues no work. Never launch with partially refreshed parameters.
            cudaGraphExecDestroy(r->exec);
            r->exec = nullptr;
            cudaGetLastError();
            e = cudaSuccess;
        }
    }
    if (!e) {
        if (err && errlen > 0) err[0] = 0;
        e = submit(r, Pass::Direct, st, i0, i1, ta, fl, mk, err, errlen);
        if (e && err && errlen > 0 && err[0]) return 1;
    }
    if (e) seterr(err, errlen, "afx_rife_run: %s", cudaGetErrorString(e));
    return e ? 1 : 0;
}

}  // extern "C"
