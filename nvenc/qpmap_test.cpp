// QP map test, no GPU: builds the encoder's QP delta map (nvenc/hostlib/nvh.cpp nvh_build_qp_map) for the cases of a text file and dumps
// each one, for harness/qpmap_local_check.py to compare with the harness's independent Python port (lib_artifacts.qp_map_expected).
// Only the settings, the mask and the map builder run: no device, no encoder. Built and run by tools/wsl/check_msvc.sh (it links the whole
// host C++ library into this program, so an unresolved symbol anywhere in nvenc/hostlib or nvenc/encoder fails that link).
//
//   qpmap_test.exe <cases.txt> <out dir>
// One case per line: name eye_w eye_h foveated cs_x cs_y sh_x sh_y er_x er_y center_delta edge_delta transition band n_left <2 n_left floats> n_right <2 n_right floats>
#define NOMINMAX
#include "hostlib/nvh.h"
#include <cstdio>
#include <fstream>
#include <sstream>
#include <string>
#include <vector>

void nvh_build_qp_map(int W, int H);   // nvh.cpp

int main(int argc, char** argv) {
    if (argc < 3) { fprintf(stderr, "usage: qpmap_test <cases.txt> <out dir>\n"); return 2; }
    std::ifstream in(argv[1]);
    std::string line; int done = 0, failed = 0;
    while (std::getline(in, line)) {
        if (line.empty() || line[0] == '#') continue;
        std::istringstream s(line);
        std::string name; int ew, eh, fov, cd, ed, codec; double cx, cy, sx, sy, rx, ry, t, band;
        if (!(s >> name >> ew >> eh >> fov >> cx >> cy >> sx >> sy >> rx >> ry >> cd >> ed >> t >> band >> codec)) { fprintf(stderr, "bad case line: %s\n", line.c_str()); failed++; continue; }
        std::vector<float> poly[2];
        for (int e = 0; e < 2; e++) { int n = 0; s >> n; poly[e].resize((size_t)n * 2); for (auto& v : poly[e]) s >> v; }
        nvh_set("codec", codec);   // 1 HEVC, 2 AV1: the map's block and top value (CodecTraits.h)
        nvh_set("eye_resolution_width", ew); nvh_set("eye_resolution_height", eh); nvh_set("enable_foveated_encoding", fov);
        nvh_set_f("foveation_center_size_x", cx); nvh_set_f("foveation_center_size_y", cy);
        nvh_set_f("foveation_center_shift_x", sx); nvh_set_f("foveation_center_shift_y", sy);
        nvh_set_f("foveation_edge_ratio_x", rx); nvh_set_f("foveation_edge_ratio_y", ry);
        nvh_set("nvenc_qp_map", 1); nvh_set("qp_map_center_delta", cd); nvh_set("qp_map_edge_delta", ed);
        nvh_set_f("qp_map_transition", t); nvh_set_f("mask_band", band);
        for (int e = 0; e < 2; e++) nvh_set_mask(e, poly[e].empty() ? nullptr : poly[e].data(), (int)poly[e].size() / 2);
        int w = 0, h = 0;
        nvh_encoded_size(&w, &h);
        nvh_build_qp_map(w, h);
        const std::string path = std::string(argv[2]) + "\\" + name + ".json";
        if (!nvh_qpmap_dump(path.c_str())) { fprintf(stderr, "%s: no map\n", name.c_str()); failed++; continue; }
        printf("%s: frame %dx%d\n", name.c_str(), w, h);
        done++;
    }
    printf("qpmap_test: %d maps, %d failed\n", done, failed);
    return failed ? 1 : 0;
}
