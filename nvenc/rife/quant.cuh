// E4M3 stride-one convolutions in RIFE blocks 2 and 3. Included inside the CUDA file's anonymous namespace.
// One warp computes an 8x2 rectangle and all C feature channels. Every 4 lanes own two pixels.
// The weight exporter orders B as [y,group32,x,out16,lane] uint4. Each lane holds four channels
// per pixel, arranged for the m16n8k32 instruction. Each output channel has one FP32 weight scale.
constexpr int kWeightLayout = 208;
constexpr char kMode[] = "FP8";
constexpr size_t qData(int c) { return size_t(9) * c * c; }
constexpr size_t qMeta(int c) { return size_t(c) * sizeof(float); }

size_t qBytes(int b) {
    const int c = kC[b];
    return blockBytes(b) - (b < 2 ? 0 : kConvBlock * (convW(c, c) - qData(c) - qMeta(c)));
}

using Byte = unsigned char;
using Word = unsigned;

__device__ __forceinline__ unsigned short pair8(float a, float b) {
    return __nv_cvt_float2_to_fp8x2(make_float2(a, b), __NV_SATFINITE, __NV_E4M3);
}

__device__ __forceinline__ Word pack8(float a, float b, float c, float d) {
    return Word(pair8(a, b)) | (Word(pair8(c, d)) << 16);
}

// Convert only the first feature map. The remaining layers pack their outputs directly.
template<int C>
__global__ void qPack(const __half* src, Byte* dst, int count) {
    int t = int(blockIdx.x) * 128 + threadIdx.x;
    if (t >= count * (C/4)) return;
    float2 a = __half22float2(reinterpret_cast<const __half2*>(src)[2*t]);
    float2 b = __half22float2(reinterpret_cast<const __half2*>(src)[2*t+1]);
    reinterpret_cast<Word*>(dst)[t] = pack8(a.x, a.y, b.x, b.y);
}

struct Sum8 { Word d[2]; };

__device__ __forceinline__ void dot8(Sum8& acc, uint4 a, Word b0, Word b1) {
    asm volatile("mma.sync.aligned.m16n8k32.row.col.f16.e4m3.e4m3.f16 {%0,%1}, {%2,%3,%4,%5}, {%6,%7}, {%0,%1};"
        : "+r"(acc.d[0]),"+r"(acc.d[1]) : "r"(a.x),"r"(a.y),"r"(a.z),"r"(a.w),"r"(b0),"r"(b1));
}

template<int C>
__device__ __forceinline__ void qStage(uint4* shared,const uint4* src,int stripe) {
    constexpr int N=3*(C/16)*32;
#pragma unroll
    for(int k=0;k<N;k+=128){
        int i=k+threadIdx.x;
        if(i<N) {
            unsigned dst=unsigned(__cvta_generic_to_shared(shared+i));
            asm volatile("cp.async.cg.shared.global [%0], [%1], 16;"::"r"(dst),"l"(src+N*stripe+i):"memory");
        }
    }
    asm volatile("cp.async.commit_group;":::"memory");
}

__device__ __forceinline__ float2 unpack(const Sum8& v,int r) {
    Word bits=v.d[r];
    return __half22float2(*reinterpret_cast<__half2*>(&bits));
}

template<int C, bool Last>
__global__ void qConv(const Byte* __restrict__ src,Byte* __restrict__ dst,const uint4* weights,
                      const Word* meta,const __half* bias,int width,int height) {
    constexpr int N=C/16, groups=C/32, stripes=3*groups;
    static_assert(C == 96 || C == 64, "RIFE 4.4 fine block channels");
    __shared__ uint4 filter[2][3*N*32];
    int lane=threadIdx.x&31, quad=lane>>2, t=lane&3;
    int x=blockIdx.x*8+quad, y=blockIdx.y*8+(threadIdx.x>>5)*2;
    int base=int(blockIdx.z)*height*width;
    Sum8 sums[N][2]={};
    qStage<C>(filter[0],weights,0);
#pragma unroll 1
    for(int stripe=0;stripe<stripes;stripe++){
        if(stripe+1<stripes) qStage<C>(filter[(stripe+1)&1],weights,stripe+1);
        // All threads commit the same number of groups. At the final stripe there is no lookahead.
        if(stripe+1<stripes) {asm volatile("cp.async.wait_group 1;":::"memory");}
        else {asm volatile("cp.async.wait_group 0;":::"memory");}
        __syncthreads();
        const int ky=stripe/groups, g=stripe%groups;
#pragma unroll
        for(int kx=0;kx<3;kx++){
            const int ix=x+kx-1, iy=y+ky-1;
            const int p=base+iy*width+ix;
            const bool inside=unsigned(ix)<unsigned(width);
            const bool top=inside && unsigned(iy)<unsigned(height);
            const bool bottom=inside && unsigned(iy+1)<unsigned(height);
            const Word* input=reinterpret_cast<const Word*>(src);
            int i=(p*groups+g)*8+t;
            uint4 a=make_uint4(top?input[i]:0,bottom?input[i+width*groups*8]:0,
                               top?input[i+4]:0,bottom?input[i+width*groups*8+4]:0);
#pragma unroll
            for(int j=0;j<N;j++) {
                uint4 b=filter[stripe&1][(kx*N+j)*32+lane];
                dot8(sums[j][0],a,b.x,b.y);
                dot8(sums[j][1],a,b.z,b.w);
            }
        }
        // Every warp must finish with this tile before any lane starts writing the next pair.
        __syncthreads();
    }
#pragma unroll
    for(int j=0;j<N;j++) {
        const int ch=j*16+t*4;
        const __half2* b2=reinterpret_cast<const __half2*>(bias+ch);
        float2 b0=__half22float2(b2[0]), b1=__half22float2(b2[1]);
        const float4 scale=reinterpret_cast<const float4*>(meta)[ch/4];
#pragma unroll
        for(int r=0;r<2;r++) {
            float2 lo=unpack(sums[j][0],r), hi=unpack(sums[j][1],r);
            float a=lo.x*scale.x+b0.x,b=lo.y*scale.y+b0.y,c=hi.x*scale.z+b1.x,d=hi.y*scale.w+b1.y;
            a=a<0?a*kLeaky:a; b=b<0?b*kLeaky:b; c=c<0?c*kLeaky:c; d=d<0?d*kLeaky:d;
            int pixel=base+(y+r)*width+x;
            bool valid=x<width && y+r<height;
            if constexpr(Last) {
                if(valid){
                    __half2* out=reinterpret_cast<__half2*>(dst)+(pixel*C+ch)/2;
                    out[0]=__floats2half2_rn(a,b); out[1]=__floats2half2_rn(c,d);
                }
            } else if (valid) {
                reinterpret_cast<Word*>(dst)[pixel*(C/4)+ch/4] = pack8(a,b,c,d);
            }
        }
    }
}

template<int C>
struct QLayer final : Conv {
    int width,height,batch,index;
    const Byte *src,*first;
    Byte* dst;
    const uint4* weights;
    const Word* meta;
    const __half* bias;
    QLayer(int w,int h,int n,int layer,Elem* x,Elem* y,__half* temp,const char* data,const char* sf,const char* add)
        :width(w),height(h),batch(n),index(layer),src((const Byte*)(layer?(void*)x:(void*)temp)),
         first((const Byte*)x),dst((Byte*)y),weights((const uint4*)data),meta((const Word*)sf),bias((const __half*)add){}
    cutlass::Status run(cudaStream_t stream) override {
        const int count=width*height*batch;
        if(!index){
            qPack<C><<<(count*(C/4)+127)/128,128,0,stream>>>((const __half*)first,const_cast<Byte*>(src),count);
            if(cudaPeekAtLastError()!=cudaSuccess) return cutlass::Status::kErrorInternal;
        }
        dim3 grid((width+7)/8,(height+7)/8,batch);
        if(index==7) qConv<C,true><<<grid,128,0,stream>>>(src,dst,weights,meta,bias,width,height);
        else qConv<C,false><<<grid,128,0,stream>>>(src,dst,weights,meta,bias,width,height);
        return cudaPeekAtLastError()==cudaSuccess ? cutlass::Status::kSuccess : cutlass::Status::kErrorInternal;
    }
};
