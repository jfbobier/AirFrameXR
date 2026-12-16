// Compiles the host's C++ library (nvenc/: the encoder in nvenc/encoder, our wrapper, frame generation and benchmark in nvenc/hostlib)
// into a static library linked into alvr_host. The encoder sources came from ALVR v20.14.1 (VideoEncoderNVENC, NvEncoder*, the
// foveated-encoding pass FFR, NVIDIA's sample classes); they are this repository's own code since the refactor after 1.5.4: what
// this script used to patch into build-time copies (10-bit formats, the NVENC SDK 12.2 field names, split-frame encoding, the QP map,
// zero-copy input, the reconstructed frame, the driver's error text) is in the sources themselves.
use std::{env, fs, path::{Path, PathBuf}};

/// Version information of alvr_host.exe (product, company, version from VERSION in src/vision.rs): a resource file compiled with the Windows SDK's
/// rc.exe and linked into the program. Metadata only; skipped (with a warning) where rc.exe is not available, e.g. a compile check outside Windows.
fn embed_version_info(manifest: &Path, out: &Path) {
    println!("cargo:rerun-if-changed=src/vision.rs");
    if !cfg!(windows) || env::var("CARGO_CFG_TARGET_OS").map(|t| t != "windows").unwrap_or(true) {
        return;
    }
    let vision = fs::read_to_string(manifest.join("src/vision.rs")).expect("read vision.rs");
    let version = vision
        .lines()
        .find_map(|l| l.trim().strip_prefix("pub const VERSION: &str = \"").and_then(|r| r.split('"').next().map(str::to_owned)))
        .expect("VERSION in vision.rs");
    let mut nums: Vec<String> = version.split(|c: char| !c.is_ascii_digit()).take_while(|s| !s.is_empty()).map(str::to_owned).collect();
    nums.truncate(4);
    while nums.len() < 4 {
        nums.push("0".into());
    }
    let (commas, dotted) = (nums.join(","), nums.join("."));
    let rc = format!(
        "1 VERSIONINFO\n FILEVERSION {commas}\n PRODUCTVERSION {commas}\n FILEFLAGSMASK 0x3fL\n FILEFLAGS 0x0L\n FILEOS 0x40004L\n FILETYPE 1\n FILESUBTYPE 0x0L\n\
         BEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n BLOCK \"040904b0\"\n BEGIN\n\
         VALUE \"CompanyName\", \"AirFrameXR\"\n VALUE \"FileDescription\", \"AirFrameXR streaming host\"\n VALUE \"FileVersion\", \"{dotted}\"\n\
         VALUE \"InternalName\", \"alvr_host.exe\"\n VALUE \"LegalCopyright\", \"Copyright (c) 2026 AirFrameXR, MIT License\"\n\
         VALUE \"OriginalFilename\", \"alvr_host.exe\"\n VALUE \"ProductName\", \"AirFrameXR\"\n VALUE \"ProductVersion\", \"{version}\"\n\
         END\n END\n BLOCK \"VarFileInfo\"\n BEGIN\n VALUE \"Translation\", 0x409, 1200\n END\n END\n"
    );
    let rc_path = out.join("version.rc");
    let res_path = out.join("version.res");
    fs::write(&rc_path, rc).unwrap();
    // rc.exe: PATH (a Developer prompt), else the newest Windows SDK
    let kits = PathBuf::from(env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into())).join("Windows Kits\\10\\bin");
    let mut found: Vec<PathBuf> = fs::read_dir(&kits)
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path().join("x64\\rc.exe")).filter(|p| p.exists()).collect())
        .unwrap_or_default();
    found.sort();
    let rc_exe = found.pop().unwrap_or_else(|| PathBuf::from("rc.exe"));
    match std::process::Command::new(&rc_exe).arg("/nologo").arg("/fo").arg(&res_path).arg(&rc_path).status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res_path.display()),
        _ => println!("cargo:warning=rc.exe not usable ({}): alvr_host.exe gets no version information", rc_exe.display()),
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    embed_version_info(&manifest, &PathBuf::from(env::var("OUT_DIR").unwrap()));
    // the repository's nvenc/ (the host crate is tools/host); NVENC_DIR overrides it (the WSL compile check)
    let nvenc = env::var("NVENC_DIR").map(PathBuf::from).unwrap_or_else(|_| manifest.join("../../nvenc"));
    let enc = nvenc.join("encoder");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    // the two shaders of the foveated-encoding pass, as bytes the C++ side links (ALVR's Rust side did this with include_bytes!)
    let mut cso = String::from("extern \"C\" {\n");
    for (name, file) in [("QUAD_SHADER", "QuadVertexShader.cso"), ("COMPRESS_AXIS_ALIGNED", "CompressAxisAlignedPixelShader.cso")] {
        let bytes = fs::read(enc.join("platform/win32").join(file)).expect("read cso");
        cso.push_str(&format!("static const unsigned char {name}_DATA[] = {{{}}};\n", bytes.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",")));
        cso.push_str(&format!("const unsigned char* {name}_CSO_PTR = {name}_DATA;\nunsigned int {name}_CSO_LEN = {};\n", bytes.len()));
    }
    cso.push_str("}\n");
    let cso_path = out.join("cso_data.cpp");
    fs::write(&cso_path, cso).unwrap();

    let mut b = cc::Build::new();
    b.cpp(true)
        .flag("/std:c++17")
        .flag("/EHsc")
        .define("NOMINMAX", None)
        .include(&enc)   // "alvr_server/Settings.h", "alvr_server/nvEncodeAPI.h" (NVENC SDK 12.2), "alvr_stubs.h"
        .include(enc.join("platform/win32/d3d-render-utils"))
        .include(enc.join("platform/win32"))
        .include(&nvenc)
        .include(nvenc.join("hostlib"))
        .include(nvenc.join("../ovrshim"))
        .include(nvenc.join("../third_party/stb"))
        .include(nvenc.join("../third_party/nvof")) // NVIDIA Optical Flow API headers (MIT notice); the engine is in the driver (nvofapi64.dll)
        // the neural network's C interface (neural.cpp loads airframexr_rife.dll at run time; the DLL is built apart: nvenc/rife/build.ps1)
        .include(nvenc.join("rife"))
        .file(nvenc.join("hostlib/nvh.cpp"))
        .file(nvenc.join("hostlib/nvh_ipc.cpp"))
        .file(nvenc.join("hostlib/nvh_fg.cpp"))
        .file(nvenc.join("hostlib/nvh_gpu.cpp"))
        .file(nvenc.join("hostlib/framegen.cpp"))
        .file(nvenc.join("hostlib/neural.cpp"))
        .file(nvenc.join("hostlib/bench.cpp"))
        .file(enc.join("alvr_stubs.cpp"))
        .file(enc.join("platform/win32/VideoEncoderNVENC.cpp"))
        .file(enc.join("platform/win32/NvEncoder.cpp"))
        .file(enc.join("platform/win32/NvEncoderD3D11.cpp"))
        .file(enc.join("platform/win32/shared/d3drender.cpp"))
        .file(enc.join("platform/win32/FFR.cpp"))
        .file(&cso_path)
        .file(enc.join("platform/win32/d3d-render-utils/RenderPipeline.cpp"))
        .file(enc.join("platform/win32/d3d-render-utils/RenderUtils.cpp"))
        .file(enc.join("ALVR-common/exception.cpp"))
        .warnings(false);
    // The simrig (docs/DEVELOPMENT.md): the viewer and its hooks exist only with the cargo feature, never in a normal or release build.
    if env::var_os("CARGO_FEATURE_SIMRIG").is_some() {
        b.define("AIRFRAMEXR_SIMRIG", None).file(nvenc.join("hostlib/simviewer.cpp"));
    }
    // NVH_SKIP_CC=1: type-check only (cargo check on a machine without MSVC, e.g. WSL): the C++ library is not compiled or linked.
    if env::var_os("NVH_SKIP_CC").is_none() {
        b.compile("nvh");
        for l in ["d3d11", "dxgi", "d3dcompiler", "user32", "advapi32"] {
            println!("cargo:rustc-link-lib={l}");
        }
    }
    println!("cargo:rerun-if-changed={}", nvenc.display());
    // 2.0.4: the shim's IPC headers are compiled into the host (nvh_internal.h includes ipc_win.h, which includes ipc.h) and live outside
    // the nvenc tree: an edit to them alone left the C++ library as it was, and a build that reported success ran the old layout.
    println!("cargo:rerun-if-changed={}", nvenc.join("../ovrshim/ipc.h").display());
    println!("cargo:rerun-if-changed={}", nvenc.join("../ovrshim/ipc_win.h").display());
    println!("cargo:rerun-if-env-changed=NVENC_DIR");
    println!("cargo:rerun-if-env-changed=NVH_SKIP_CC");
    println!("cargo:rerun-if-changed={}", nvenc.join("../third_party/stb").display());
    println!("cargo:rerun-if-changed={}", nvenc.join("../third_party/nvof").display());
}
