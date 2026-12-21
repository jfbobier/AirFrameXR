// Lab-only, one row per OpenXR frame. The app still waits for the real runtime.
#pragma once
#include <array>
#include <charconv>
#include <fstream>
#include <string>
#include <vector>

namespace trace_load {
struct Work {
    int cpuUs, blockMs, copies, postUs;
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
    if (!next() || row != "frame,cpu_us,block_ms,gpu_copies,post_us") return false;
    for (int i = 1; i <= frames; ++i) {
        if (!next()) return false;
        int values[5]{};
        const char* p = row.data();
        const char* end = p + row.size();
        for (int j = 0; j < 5; ++j) {
            if (p == end || *p < '0' || *p > '9') return false;
            auto result = std::from_chars(p, end, values[j]);
            if (result.ec != std::errc{}) return false;
            p = result.ptr;
            if (j != 4 && (p == end || *p++ != ',')) return false;
        }
        if (p != end || values[0] != i || values[1] > 250000 || values[2] > 250 ||
            values[3] > 256 || values[4] > 250000) return false;
        work.push_back({values[1], values[2], values[3], values[4]});
    }
    return !next() && stream.eof();
}

#ifdef _WIN32
// Measure the copy workload only. Read back older frames without flushing or waiting.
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
