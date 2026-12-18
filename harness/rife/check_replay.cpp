// Standalone ABI 1 regression test. Build and run instructions in docs/NEURAL_RIFE_CUDA.md.
// Compare the DLL's internal replay with the individual launches recorded by an external caller.
// Every call uses the same network handle. Change time alone, then the input and output mappings.
#include "airframexr_rife.h"
#include <cuda_runtime_api.h>

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <vector>

static void check(bool ok, const char* message) {
    if (!ok) {
        std::fprintf(stderr, "%s\n", message);
        std::exit(1);
    }
}
static void cu(cudaError_t e) { check(e == cudaSuccess, cudaGetErrorString(e)); }

static void test(const wchar_t* weights, int n, int w, int h) {
    char err[512] = {};
    auto* net = afx_rife_create(weights, n, w, h, err, sizeof err);
    check(net != nullptr, err);
    std::puts(afx_rife_info(net));
    check(std::strstr(afx_rife_info(net), ", graph)") != nullptr, "internal graph creation failed");
    cudaStream_t stream;
    cu(cudaStreamCreateWithFlags(&stream, cudaStreamNonBlocking));

    // Two independent pairs of device mappings, each with a separate flow buffer and mask.
    const size_t count = size_t(n) * w * h;
    float *frames[2], *flow[2], *mask[2];
    std::vector<float> input(count * 3);
    std::mt19937 rnd(44);
    for (int i = 0; i < 2; ++i) {
        cu(cudaMalloc((void**)&frames[i], count * 3 * sizeof(float)));
        cu(cudaMalloc((void**)&flow[i], count * 4 * sizeof(float)));
        cu(cudaMalloc((void**)&mask[i], count * sizeof(float)));
        for (auto& f : input) f = float(rnd() & 255) / 255.f;
        cu(cudaMemcpy(frames[i], input.data(), count * 3 * sizeof(float), cudaMemcpyHostToDevice));
    }
    cu(cudaDeviceSynchronize());

    const float times[][4] = {{.5f,.5f,.5f,.5f}, {1.f/3,2.f/3,.5f,.25f}, {2.f/3,1.f/3,.25f,.5f}};
    auto run = [&](int pair, int dest, int t) {
        check(!afx_rife_run(net, uint64_t(frames[pair]), uint64_t(frames[1-pair]), times[t],
                            uint64_t(flow[dest]), uint64_t(mask[dest]), stream, err, sizeof err), err);
    };
    auto clear = [&](int i) {
        cu(cudaMemsetAsync(flow[i], 0xff, count * 4 * sizeof(float), stream));
        cu(cudaMemsetAsync(mask[i], 0xff, count * sizeof(float), stream));
    };
    auto read = [&](int i) {
        cu(cudaStreamSynchronize(stream));
        std::vector<float> data(count * 5);
        cu(cudaMemcpy(data.data(), flow[i], count * 4 * sizeof(float), cudaMemcpyDeviceToHost));
        cu(cudaMemcpy(data.data() + count * 4, mask[i], count * sizeof(float), cudaMemcpyDeviceToHost));
        for (float f : data) check(std::isfinite(f), "non-finite or unwritten field");
        return data;
    };
    auto reference = [&](int pair, int dest, int t) {
        cudaGraph_t graph;
        cudaGraphExec_t exec;
        cu(cudaStreamBeginCapture(stream, cudaStreamCaptureModeThreadLocal));
        run(pair, dest, t);
        cu(cudaStreamEndCapture(stream, &graph));
        size_t nodes = 0;
        cu(cudaGraphGetNodes(graph, nullptr, &nodes));
        // Four input warps, 44 convolutions, two E4M3 conversions and one field reconstruction.
        check(nodes == 51, "caller capture did not record the RIFE 4.4 kernel chain");
        cu(cudaGraphInstantiate(&exec, graph, 0));
        clear(dest);
        cu(cudaGraphLaunch(exec, stream));
        auto data = read(dest);
        cu(cudaGraphExecDestroy(exec));
        cu(cudaGraphDestroy(graph));
        return data;
    };
    auto verify = [&](int i, const std::vector<float>& expected) {
        auto actual = read(i);
        check(!std::memcmp(actual.data(), expected.data(), expected.size() * sizeof(float)), "graph changed a field");
    };

    run(0, 0, 0);
    cu(cudaStreamSynchronize(stream));
    auto middle = reference(0, 0, 0);
    auto first = reference(0, 0, 1);
    auto second = reference(1, 1, 2);
    check(middle != first && first != second, "uninformative fixture");
    // Queue both outputs before waiting. A second parameter update must leave the first launch intact.
    clear(0);
    clear(1);
    run(0, 0, 1);
    run(1, 1, 2);
    verify(0, first);
    verify(1, second);
    clear(0);
    run(0, 0, 0);
    verify(0, middle);
    clear(0);
    run(0, 0, 1);
    verify(0, first);

    afx_rife_destroy(net);
    for (int i = 0; i < 2; ++i) {
        cu(cudaFree(frames[i]));
        cu(cudaFree(flow[i]));
        cu(cudaFree(mask[i]));
    }
    cu(cudaStreamDestroy(stream));
}

int wmain(int argc, wchar_t** argv) {
    check(argc == 2, "usage: check_replay.exe path-to-rife44.afxw");
    check(afx_rife_abi() == AFX_RIFE_ABI, "wrong RIFE DLL");
    test(argv[1], 1, 128, 96);
    test(argv[1], 2, 672, 576);
    test(argv[1], 3, 96, 128);
    test(argv[1], 4, 320, 288);
    std::puts("PASS: internal replay matches external capture bit for bit");
}
