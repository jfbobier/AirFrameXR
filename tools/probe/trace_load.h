// Lab-only, one row per OpenXR frame. The app still waits for the real runtime.
#pragma once
#include <array>
#include <charconv>
#include <fstream>
#include <string>
#include <vector>
#ifdef _WIN32
#include <d3dcompiler.h>
#endif

namespace trace_load {
struct Work {
    int cpuUs, blockMs, copies, alu, postUs;
};

inline bool read(const char* path, int frames, std::vector<Work>& work) {
    if (!path || !*path || frames <= 0) return false;
    std::ifstream stream(path);
    std::string row;
    auto next = [&]() {
        if (!std::getline(stream, row)) return false;
        if (!row.empty() && row.back() == '\r') row.pop_back();
        return true;
    };
    if (!next() || row != "frame,cpu_us,block_ms,gpu_copies,gpu_alu,post_us") return false;
    for (int i = 1; i <= frames; ++i) {
        if (!next()) return false;
        int values[6]{};
        const char* p = row.data();
        const char* end = p + row.size();
        for (int j = 0; j < 6; ++j) {
            if (p == end || *p < '0' || *p > '9') return false;
            auto result = std::from_chars(p, end, values[j]);
            if (result.ec != std::errc{}) return false;
            p = result.ptr;
            if (j != 5 && (p == end || *p++ != ',')) return false;
        }
        if (p != end || values[0] != i || values[1] > 250000 || values[2] > 250 ||
            values[3] > 256 || values[4] > 1024 || values[5] > 250000) return false;
        work.push_back({values[1], values[2], values[3], values[4], values[5]});
    }
    return !next() && stream.eof();
}

#ifdef _WIN32
// Arithmetic GPU work, the counterpart of the copies (memory traffic). The shader is NVIDIA's synthetic workload from NRI Samples
// (github.com/NVIDIA-RTX/NRISamples, Shaders/Compute.cs.hlsl, Copyright (c) 2014-2021 NVIDIA Corporation, MIT licence:
// third_party/licenses/NRISamples-LICENSE.txt), unchanged but for the D3D11 binding (register u0, the buffer renamed, the thread ID read
// from SV_DispatchThreadID's x). One unit is one dispatch of kAluGroups groups of 256 threads, a quarter of the sample's (NVIDIA: about 1 ms
// on an RTX 4080).
// Durations differ per GPU: calibrate them (harness/pacing_load.py calibrate --unit alu).
constexpr UINT kAluGroups = 9500;
constexpr char kAluShader[] = R"(
struct WorkloadData {
    float value;
    float unused;
};

RWStructuredBuffer<WorkloadData> workload : register(u0);

uint3 pcg3d(uint3 v) {
    v = v * 1664525u + 1013904223u;

    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;

    v ^= v >> 16u;

    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;

    return v;
}

[numthreads(256, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint threadID = id.x;
    float value = workload[threadID].value;
    uint3 result = uint3(asuint(value), asuint(value) >> 12, asuint(value) * asuint(value));

    [loop]
    for (uint i = 0; i < 128; i++)
        result = pcg3d(result);

    workload[threadID].value = result.x * result.y * result.z;
}
)";

struct AluLoad {
    ID3D11ComputeShader* cs{};
    ID3D11Buffer* buffer{};
    ID3D11UnorderedAccessView* uav{};
    ~AluLoad() {
        if (uav) uav->Release();
        if (buffer) buffer->Release();
        if (cs) cs->Release();
    }
    bool init(ID3D11Device* dev) {
        ID3DBlob *code{}, *errors{};
        const HRESULT hr = D3DCompile(kAluShader, sizeof(kAluShader) - 1, "trace_load_alu", nullptr, nullptr, "main", "cs_5_0",
                                      D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &code, &errors);
        if (errors) errors->Release();
        if (FAILED(hr) || !code) return false;
        const bool built = SUCCEEDED(dev->CreateComputeShader(code->GetBufferPointer(), code->GetBufferSize(), nullptr, &cs));
        code->Release();
        if (!built) return false;
        D3D11_BUFFER_DESC bd{};
        bd.ByteWidth = kAluGroups * 256 * 8;
        bd.Usage = D3D11_USAGE_DEFAULT;
        bd.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
        bd.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED;
        bd.StructureByteStride = 8;
        if (FAILED(dev->CreateBuffer(&bd, nullptr, &buffer))) return false;
        D3D11_UNORDERED_ACCESS_VIEW_DESC ud{};
        ud.Format = DXGI_FORMAT_UNKNOWN;
        ud.ViewDimension = D3D11_UAV_DIMENSION_BUFFER;
        ud.Buffer.NumElements = kAluGroups * 256;
        return SUCCEEDED(dev->CreateUnorderedAccessView(buffer, &ud, &uav));
    }
    // D3D11 orders dispatches that write the same UAV, so n units take n times one unit. The state is cleared for the scene's draws.
    void run(ID3D11DeviceContext* ctx, int n) {
        if (n <= 0 || !cs) return;
        ctx->CSSetShader(cs, nullptr, 0);
        ctx->CSSetUnorderedAccessViews(0, 1, &uav, nullptr);
        for (int k = 0; k < n; ++k) ctx->Dispatch(kAluGroups, 1, 1);
        ID3D11UnorderedAccessView* none = nullptr;
        ctx->CSSetUnorderedAccessViews(0, 1, &none, nullptr);
        ctx->CSSetShader(nullptr, nullptr, 0);
    }
};

// Measure the copy and compute workload only. Read back older frames without flushing or waiting.
// If the GPU has not finished a slot, skip sampling the new frame instead of stalling.
struct GpuTimes {
    struct Slot {
        ID3D11Query *interval{}, *start{}, *finish{};
        int frame{};
    };
    std::array<Slot, 8> slots{};
    ~GpuTimes() {
        for (auto& slot : slots) {
            if (slot.interval) slot.interval->Release();
            if (slot.start) slot.start->Release();
            if (slot.finish) slot.finish->Release();
        }
    }
    bool init(ID3D11Device* dev) {
        for (auto& slot : slots) {
            D3D11_QUERY_DESC q{D3D11_QUERY_TIMESTAMP_DISJOINT, 0};
            if (FAILED(dev->CreateQuery(&q, &slot.interval))) return false;
            q.Query = D3D11_QUERY_TIMESTAMP;
            if (FAILED(dev->CreateQuery(&q, &slot.start)) || FAILED(dev->CreateQuery(&q, &slot.finish))) return false;
        }
        return true;
    }
    Slot* begin(ID3D11DeviceContext* ctx, int frame, int& sampled, double& ms) {
        auto& slot = slots[(frame - 1) % slots.size()];
        if (slot.frame) {
            UINT64 a{}, b{};
            D3D11_QUERY_DATA_TIMESTAMP_DISJOINT d{};
            const UINT flags = D3D11_ASYNC_GETDATA_DONOTFLUSH;
            if (ctx->GetData(slot.interval, &d, sizeof(d), flags) != S_OK ||
                ctx->GetData(slot.start, &a, sizeof(a), flags) != S_OK ||
                ctx->GetData(slot.finish, &b, sizeof(b), flags) != S_OK) return nullptr;
            if (!d.Disjoint && d.Frequency && b >= a) {
                sampled = slot.frame;
                ms = (b - a) * 1000.0 / d.Frequency;
            }
        }
        slot.frame = frame;
        ctx->Begin(slot.interval);
        ctx->End(slot.start);
        return &slot;
    }
    void end(ID3D11DeviceContext* ctx, Slot* slot) {
        if (!slot) return;
        ctx->End(slot->finish);
        ctx->End(slot->interval);
    }
};
#endif
} // namespace trace_load
