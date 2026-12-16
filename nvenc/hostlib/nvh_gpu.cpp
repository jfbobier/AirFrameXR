// The GPU around the encoder: NVML (identity, 1 Hz samples), the adapter the encoder runs on, memory numbers, the process's GPU scheduling class.
#include "nvh_internal.h"

long nvh_set_gpu_scheduling(int cls) {
    typedef long(APIENTRY * PFN)(HANDLE, int);
    HMODULE gdi = LoadLibraryW(L"gdi32.dll");
    if (!gdi) return -1;
    PFN fn = (PFN)GetProcAddress(gdi, "D3DKMTSetProcessSchedulingPriorityClass");
    if (!fn) return -2;
    return fn(GetCurrentProcess(), std::max(0, std::min(5, cls)));
}

// ---- NVML (nvml.dll ships with the NVIDIA driver): GPU identity for the system check, 1 Hz samples for the debug log ------------
namespace {
typedef int (*FnVoid)();
typedef int (*FnHandle)(unsigned, void**);
typedef int (*FnCount)(unsigned*);
struct NvmlPci { char busIdLegacy[16]; unsigned domain, bus, device, pciDeviceId, pciSubSystemId; char busId[32]; };
typedef int (*FnPci)(void*, NvmlPci*);
typedef int (*FnStr)(void*, char*, unsigned);
typedef int (*FnSysStr)(char*, unsigned);
typedef int (*FnU)(void*, unsigned*);
typedef int (*FnU2)(void*, unsigned*, unsigned*);
typedef int (*FnIU)(void*, int, unsigned*);
typedef int (*FnI)(void*, int*);
typedef int (*FnULL)(void*, unsigned long long*);
struct NvmlUtil { unsigned gpu, memory; };
struct NvmlMem { unsigned long long total, free, used; };
typedef int (*FnUtil)(void*, NvmlUtil*);
typedef int (*FnMem)(void*, NvmlMem*);
struct Nvml {
    bool tried = false, ok = false; void* dev = nullptr;
    unsigned pciDeviceId = 0, pciSubSystemId = 0;   // of the chosen device (matches the DXGI adapter's DeviceId / SubSysId)
    std::string gpus;                               // JSON list of every NVIDIA GPU found, for the logs and the system check
    int chosen = 0, count = 0;
    FnStr name = nullptr; FnSysStr driver = nullptr; FnU arch = nullptr; FnUtil util = nullptr; FnU2 enc = nullptr, dec = nullptr;
    FnIU clock = nullptr; FnU power = nullptr; FnIU temp = nullptr; FnI pstate = nullptr; FnMem mem = nullptr; FnULL reasons = nullptr;
} g_nvml;
bool nvml() {
    if (g_nvml.tried) return g_nvml.ok;
    g_nvml.tried = true;
    HMODULE h = LoadLibraryA("nvml.dll");
    if (!h) { char p[MAX_PATH]; if (GetEnvironmentVariableA("ProgramW6432", p, MAX_PATH)) { strcat_s(p, "\\NVIDIA Corporation\\NVSMI\\nvml.dll"); h = LoadLibraryA(p); } }
    if (!h) return false;
    auto init = (FnVoid)GetProcAddress(h, "nvmlInit_v2"); auto get = (FnHandle)GetProcAddress(h, "nvmlDeviceGetHandleByIndex_v2");
    auto count = (FnCount)GetProcAddress(h, "nvmlDeviceGetCount_v2");
    if (!init || !get || init() != 0) return false;
    g_nvml.name = (FnStr)GetProcAddress(h, "nvmlDeviceGetName"); g_nvml.driver = (FnSysStr)GetProcAddress(h, "nvmlSystemGetDriverVersion");
    g_nvml.arch = (FnU)GetProcAddress(h, "nvmlDeviceGetArchitecture"); g_nvml.util = (FnUtil)GetProcAddress(h, "nvmlDeviceGetUtilizationRates");
    g_nvml.enc = (FnU2)GetProcAddress(h, "nvmlDeviceGetEncoderUtilization"); g_nvml.dec = (FnU2)GetProcAddress(h, "nvmlDeviceGetDecoderUtilization");
    g_nvml.clock = (FnIU)GetProcAddress(h, "nvmlDeviceGetClockInfo"); g_nvml.power = (FnU)GetProcAddress(h, "nvmlDeviceGetPowerUsage");
    g_nvml.temp = (FnIU)GetProcAddress(h, "nvmlDeviceGetTemperature"); g_nvml.pstate = (FnI)GetProcAddress(h, "nvmlDeviceGetPerformanceState");
    g_nvml.mem = (FnMem)GetProcAddress(h, "nvmlDeviceGetMemoryInfo");
    g_nvml.reasons = (FnULL)GetProcAddress(h, "nvmlDeviceGetCurrentClocksEventReasons");
    if (!g_nvml.reasons) g_nvml.reasons = (FnULL)GetProcAddress(h, "nvmlDeviceGetCurrentClocksThrottleReasons");
    // Every NVIDIA GPU, not device 0: a PC with two (an older card next to the new one, a laptop with an eGPU) must use the right one.
    // AIRFRAMEXR_GPU (an index or a part of the name) forces a choice; otherwise the newest architecture, then the most memory.
    auto pci = (FnPci)GetProcAddress(h, "nvmlDeviceGetPciInfo_v3"); if (!pci) pci = (FnPci)GetProcAddress(h, "nvmlDeviceGetPciInfo_v2");
    unsigned n = 0;
    if (count) count(&n); else n = 1;
    char want[96] = ""; GetEnvironmentVariableA("AIRFRAMEXR_GPU", want, sizeof want);
    int best = -1; unsigned bestArch = 0; unsigned long long bestMem = 0; bool forced = false;
    g_nvml.gpus = "[";
    for (unsigned i = 0; i < n; i++) {
        void* d = nullptr;
        if (get(i, &d) != 0) continue;
        char nm[96] = "?"; unsigned arch = 0xFFFFFFFF; NvmlMem m{}; NvmlPci pi{};
        if (g_nvml.name) g_nvml.name(d, nm, sizeof nm);
        if (g_nvml.arch) g_nvml.arch(d, &arch);
        if (g_nvml.mem) g_nvml.mem(d, &m);
        if (pci) pci(d, &pi);
        std::string lower = nm; for (auto& c : lower) c = (char)tolower(c);
        std::string w = want; for (auto& c : w) c = (char)tolower(c);
        if (!w.empty()) {
            bool isIdx = std::all_of(w.begin(), w.end(), ::isdigit);
            if ((isIdx && (unsigned)atoi(w.c_str()) == i) || (!isIdx && lower.find(w) != std::string::npos)) { best = (int)i; forced = true; g_nvml.dev = d; g_nvml.pciDeviceId = pi.pciDeviceId; g_nvml.pciSubSystemId = pi.pciSubSystemId; }
        }
        if (!forced && (best < 0 || (arch != 0xFFFFFFFF ? arch : 0) > bestArch || ((arch != 0xFFFFFFFF ? arch : 0) == bestArch && m.total > bestMem))) {
            best = (int)i; bestArch = arch != 0xFFFFFFFF ? arch : 0; bestMem = m.total; g_nvml.dev = d; g_nvml.pciDeviceId = pi.pciDeviceId; g_nvml.pciSubSystemId = pi.pciSubSystemId;
        }
        for (char* c = nm; *c; c++) if (*c == '"' || *c == '\\') *c = ' ';
        char row[200]; snprintf(row, sizeof row, "%s{\"i\":%u,\"name\":\"%s\",\"arch\":%d,\"vram_mb\":%llu}", i ? "," : "", i, nm, arch == 0xFFFFFFFF ? -1 : (int)arch, m.total >> 20);
        g_nvml.gpus += row;
    }
    g_nvml.gpus += "]";
    g_nvml.count = (int)n;
    if (best < 0 || !g_nvml.dev) return false;
    g_nvml.chosen = best;
    g_nvml.ok = true;
    return true;
}
const char* arch_name(unsigned a) {
    switch (a) { case 2: return "Kepler"; case 3: return "Maxwell"; case 4: return "Pascal"; case 5: return "Volta"; case 6: return "Turing";
                 case 7: return "Ampere"; case 8: return "Ada"; case 9: return "Hopper"; case 10: return "Blackwell"; default: return "unknown"; }
}
} // namespace

// The highest NVENC API version the installed driver supports, major << 4 | minor (12.2 = 0xC2), 0 when there is no NVENC library.
static unsigned nvencMaxApiVersion() {
    HMODULE h = LoadLibraryA("nvEncodeAPI64.dll");
    if (!h) return 0;
    typedef int (__stdcall *GetMax)(uint32_t*);
    auto f = (GetMax)GetProcAddress(h, "NvEncodeAPIGetMaxSupportedVersion");
    uint32_t v = 0;
    if (!f || f(&v) != 0) v = 0;
    FreeLibrary(h);
    return v;
}

// {"nvml":1,"name":..,"driver":..,"arch":8,"arch_name":"Ada","vram_mb":..,"nvenc_api":"12.2"} (arch: NVML architecture number, Ada = 8, Blackwell = 10;
// nvenc_api: highest NVENC API version of the driver, "" when none; the host is built against 12.2)
int nvh_gpu_info(char* buf, int len) {
    const unsigned nv = nvencMaxApiVersion();
    char nvs[16] = ""; if (nv) snprintf(nvs, sizeof nvs, "%u.%u", nv >> 4, nv & 15);
    if (!nvml()) { snprintf(buf, len, "{\"nvml\":0,\"nvenc_api\":\"%s\"}", nvs); return 0; }
    char name[96] = "?", drv[64] = "?"; unsigned arch = 0xFFFFFFFF; NvmlMem m{};
    if (g_nvml.name) g_nvml.name(g_nvml.dev, name, sizeof name);
    if (g_nvml.driver) g_nvml.driver(drv, sizeof drv);
    if (g_nvml.arch) g_nvml.arch(g_nvml.dev, &arch);
    if (g_nvml.mem) g_nvml.mem(g_nvml.dev, &m);
    for (char* c = name; *c; c++) if (*c == '"' || *c == '\\') *c = ' ';
    return snprintf(buf, len, "{\"nvml\":1,\"name\":\"%s\",\"driver\":\"%s\",\"arch\":%d,\"arch_name\":\"%s\",\"vram_mb\":%llu,\"chosen\":%d,\"nvenc_api\":\"%s\",\"gpus\":%s}",
                    name, drv, arch == 0xFFFFFFFF ? -1 : (int)arch, arch_name(arch), m.total >> 20, g_nvml.chosen, nvs, g_nvml.gpus.c_str());
}

// One CSV row: gpu%,mem%,enc%,dec%,graphics MHz,memory MHz,video MHz,power W,temp C,pstate,vram used MB,clock event reasons
int nvh_gpu_sample(char* buf, int len) {
    if (!nvml()) return 0;
    NvmlUtil u{}; unsigned enc = 0, dec = 0, sp = 0, cg = 0, cm = 0, cv = 0, pw = 0, t = 0; int ps = -1; NvmlMem m{}; unsigned long long r = 0;
    if (g_nvml.util) g_nvml.util(g_nvml.dev, &u);
    if (g_nvml.enc) g_nvml.enc(g_nvml.dev, &enc, &sp);
    if (g_nvml.dec) g_nvml.dec(g_nvml.dev, &dec, &sp);
    if (g_nvml.clock) { g_nvml.clock(g_nvml.dev, 0, &cg); g_nvml.clock(g_nvml.dev, 2, &cm); g_nvml.clock(g_nvml.dev, 3, &cv); }
    if (g_nvml.power) g_nvml.power(g_nvml.dev, &pw);
    if (g_nvml.temp) g_nvml.temp(g_nvml.dev, 0, &t);
    if (g_nvml.pstate) g_nvml.pstate(g_nvml.dev, &ps);
    if (g_nvml.mem) g_nvml.mem(g_nvml.dev, &m);
    if (g_nvml.reasons) g_nvml.reasons(g_nvml.dev, &r);
    return snprintf(buf, len, "%u,%u,%u,%u,%u,%u,%u,%.1f,%u,P%d,%llu,0x%llx", u.gpu, u.memory, enc, dec, cg, cm, cv, pw / 1000.0, t, ps, m.used >> 20, r);
}

// ---- the NVIDIA adapter the encoder runs on ---------------------------------------------------------------------------------
bool nvml_chosen_ids(unsigned* dev, unsigned* sub) {
    if (!nvml() || g_nvml.pciDeviceId == 0) return false;
    *dev = g_nvml.pciDeviceId >> 16; *sub = g_nvml.pciSubSystemId;
    return true;
}

static LUID g_adapterLuid{}; static bool g_haveAdapterLuid = false;   // the adapter the encoder runs on (for nvh_mem_sample)

// One CSV row for the periodic memory line (release builds: a handful of cheap calls every 30 s): this process' private MB, working set MB, handles,
// free RAM MB, total RAM MB, the GPU's used MB and total MB (NVML, every process), this process' VRAM MB and its budget MB (DXGI: the budget shrinks when
// other applications want memory, the usage is what the host and its shared textures hold).
int nvh_mem_sample(char* buf, int len) {
    PROCESS_MEMORY_COUNTERS_EX pc{}; pc.cb = sizeof pc;
    K32GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS*)&pc, sizeof pc);
    DWORD handles = 0; GetProcessHandleCount(GetCurrentProcess(), &handles);
    MEMORYSTATUSEX ms{}; ms.dwLength = sizeof ms; GlobalMemoryStatusEx(&ms);
    unsigned long long gpuUsed = 0, gpuTotal = 0, vcur = 0, vbud = 0;
    if (nvml() && g_nvml.mem) { NvmlMem m{}; g_nvml.mem(g_nvml.dev, &m); gpuUsed = m.used >> 20; gpuTotal = m.total >> 20; }
    static IDXGIAdapter3* ad3 = nullptr; static bool tried = false;
    if (!tried && g_haveAdapterLuid) {
        tried = true;
        IDXGIFactory4* f = nullptr;
        if (SUCCEEDED(CreateDXGIFactory1(__uuidof(IDXGIFactory4), (void**)&f)) && f) { f->EnumAdapterByLuid(g_adapterLuid, __uuidof(IDXGIAdapter3), (void**)&ad3); f->Release(); }
    }
    if (ad3) { DXGI_QUERY_VIDEO_MEMORY_INFO vi{}; if (SUCCEEDED(ad3->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &vi))) { vcur = vi.CurrentUsage >> 20; vbud = vi.Budget >> 20; } }
    return snprintf(buf, len, "%llu,%llu,%lu,%llu,%llu,%llu,%llu,%llu,%llu", (unsigned long long)(pc.PrivateUsage >> 20), (unsigned long long)(pc.WorkingSetSize >> 20), (unsigned long)handles,
                    (unsigned long long)(ms.ullAvailPhys >> 20), (unsigned long long)(ms.ullTotalPhys >> 20), gpuUsed, gpuTotal, vcur, vbud);
}

int pickNvidiaAdapter(IDXGIFactory1* fac, Nvh* n) {
    unsigned wantDev = 0, wantSub = 0;
    const bool have = nvml_chosen_ids(&wantDev, &wantSub);   // NVML chose the best GPU (AIRFRAMEXR_GPU can force one): find its DXGI adapter
    int matched = -1, biggest = -1; SIZE_T bigMem = 0;
    for (UINT i = 0;; i++) {
        IDXGIAdapter1* ad = nullptr;
        if (fac->EnumAdapters1(i, &ad) != S_OK) break;
        DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); ad->Release();
        if (d.VendorId != 0x10DE || (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE)) continue;
        if (have && matched < 0 && d.DeviceId == wantDev && (wantSub == 0 || d.SubSysId == wantSub)) matched = (int)i;
        if (d.DedicatedVideoMemory > bigMem) { bigMem = d.DedicatedVideoMemory; biggest = (int)i; }
    }
    const int pick = matched >= 0 ? matched : biggest;
    if (pick < 0) return -1;
    IDXGIAdapter1* ad = nullptr;
    if (fac->EnumAdapters1((UINT)pick, &ad) == S_OK) {
        DXGI_ADAPTER_DESC1 d; ad->GetDesc1(&d); ad->Release();
        n->luid = d.AdapterLuid;
        g_adapterLuid = d.AdapterLuid; g_haveAdapterLuid = true;
        char nm[128]; WideCharToMultiByte(CP_UTF8, 0, d.Description, -1, nm, sizeof nm, nullptr, nullptr);
        n->gpuName = nm;
    }
    return pick;
}

// A marker in the encoder device's command stream (nvh.h): an event query, taken from a small pool.
int nvh_gpu_marker(void* hh) {
    auto* n = (Nvh*)hh;
    if (!n) return -1;
    int id = -1;
    if (!n->markersFree.empty()) {
        id = n->markersFree.back();
        n->markersFree.pop_back();
    } else {
        D3D11_QUERY_DESC qd{ D3D11_QUERY_EVENT, 0 };
        ID3D11Query* q = nullptr;
        if (FAILED(n->render->GetDevice()->CreateQuery(&qd, &q)) || !q) return -1;
        n->markers.push_back(q);
        id = (int)n->markers.size() - 1;
    }
    n->render->GetContext()->End(n->markers[id]);
    return id;
}

int nvh_gpu_marker_reached(void* hh, int id, int flush) {
    auto* n = (Nvh*)hh;
    if (!n || id < 0 || id >= (int)n->markers.size()) return 1;
    BOOL done = FALSE;
    const HRESULT hr = n->render->GetContext()->GetData(n->markers[id], &done, sizeof(done), flush ? 0 : D3D11_ASYNC_GETDATA_DONOTFLUSH);
    if (hr == S_FALSE) return 0;
    n->markersFree.push_back(id);   // any other answer (reached, or the device is lost) ends the wait: nothing is kept for ever
    return 1;
}
