#include "FFR.h"

#include <cstring>

#include "alvr_server/Settings.h"
#include "alvr_server/Utils.h"
#include "alvr_server/bindings.h"

using Microsoft::WRL::ComPtr;
using namespace d3d_render_utils;

namespace {

struct FoveationVars {
    uint32_t targetEyeWidth;
    uint32_t targetEyeHeight;
    uint32_t optimizedEyeWidth;
    uint32_t optimizedEyeHeight;

    float eyeWidthRatio;
    float eyeHeightRatio;

    float centerSizeX;
    float centerSizeY;
    float centerShiftX;
    float centerShiftY;
    float edgeRatioX;
    float edgeRatioY;
};

FoveationVars CalculateFoveationVars() {
    float targetEyeWidth = (float)Settings::Instance().m_renderWidth / 2;
    float targetEyeHeight = (float)Settings::Instance().m_renderHeight;

    float centerSizeX = (float)Settings::Instance().m_foveationCenterSizeX;
    float centerSizeY = (float)Settings::Instance().m_foveationCenterSizeY;
    float centerShiftX = (float)Settings::Instance().m_foveationCenterShiftX;
    float centerShiftY = (float)Settings::Instance().m_foveationCenterShiftY;
    float edgeRatioX = (float)Settings::Instance().m_foveationEdgeRatioX;
    float edgeRatioY = (float)Settings::Instance().m_foveationEdgeRatioY;

    float edgeSizeX = targetEyeWidth - centerSizeX * targetEyeWidth;
    float edgeSizeY = targetEyeHeight - centerSizeY * targetEyeHeight;

    float centerSizeXAligned
        = 1. - ceil(edgeSizeX / (edgeRatioX * 2.)) * (edgeRatioX * 2.) / targetEyeWidth;
    float centerSizeYAligned
        = 1. - ceil(edgeSizeY / (edgeRatioY * 2.)) * (edgeRatioY * 2.) / targetEyeHeight;

    float edgeSizeXAligned = targetEyeWidth - centerSizeXAligned * targetEyeWidth;
    float edgeSizeYAligned = targetEyeHeight - centerSizeYAligned * targetEyeHeight;

    float centerShiftXAligned = ceil(centerShiftX * edgeSizeXAligned / (edgeRatioX * 2.))
        * (edgeRatioX * 2.) / edgeSizeXAligned;
    float centerShiftYAligned = ceil(centerShiftY * edgeSizeYAligned / (edgeRatioY * 2.))
        * (edgeRatioY * 2.) / edgeSizeYAligned;

    float foveationScaleX = (centerSizeXAligned + (1. - centerSizeXAligned) / edgeRatioX);
    float foveationScaleY = (centerSizeYAligned + (1. - centerSizeYAligned) / edgeRatioY);

    float optimizedEyeWidth = foveationScaleX * targetEyeWidth;
    float optimizedEyeHeight = foveationScaleY * targetEyeHeight;

    // round the frame dimensions to a number of pixel multiple of 32 for the encoder
    auto optimizedEyeWidthAligned = (uint32_t)ceil(optimizedEyeWidth / 32.f) * 32;
    auto optimizedEyeHeightAligned = (uint32_t)ceil(optimizedEyeHeight / 32.f) * 32;

    float eyeWidthRatioAligned = optimizedEyeWidth / optimizedEyeWidthAligned;
    float eyeHeightRatioAligned = optimizedEyeHeight / optimizedEyeHeightAligned;

    return { (uint32_t)targetEyeWidth,
             (uint32_t)targetEyeHeight,
             optimizedEyeWidthAligned,
             optimizedEyeHeightAligned,
             eyeWidthRatioAligned,
             eyeHeightRatioAligned,
             centerSizeXAligned,
             centerSizeYAligned,
             centerShiftXAligned,
             centerShiftYAligned,
             edgeRatioX,
             edgeRatioY };
}
}

void FFR::GetOptimizedResolution(uint32_t* width, uint32_t* height) {
    auto fovVars = CalculateFoveationVars();
    *width = fovVars.optimizedEyeWidth * 2;
    *height = fovVars.optimizedEyeHeight;
}

FFR::FFR(ID3D11Device* device)
    : mDevice(device) { }

void FFR::Initialize(ID3D11Texture2D* compositionTexture) {
    auto fovVars = CalculateFoveationVars();
    mFovBuffer = CreateBuffer(mDevice.Get(), fovVars);
    const float vars[8] = { fovVars.eyeWidthRatio, fovVars.eyeHeightRatio, fovVars.centerSizeX, fovVars.centerSizeY,
                            fovVars.centerShiftX, fovVars.centerShiftY, fovVars.edgeRatioX, fovVars.edgeRatioY };
    memcpy(mFovVars, vars, sizeof mFovVars);
    mComposition = compositionTexture;
    mFoveated = Settings::Instance().m_enableFoveatedEncoding;

    std::vector<uint8_t> quadShaderCSO(
        QUAD_SHADER_CSO_PTR, QUAD_SHADER_CSO_PTR + QUAD_SHADER_CSO_LEN
    );
    mQuadVertexShader = CreateVertexShader(mDevice.Get(), quadShaderCSO);

    if (!mFoveated) {
        mOptimizedTexture = compositionTexture;   // no foveation: the output is the source itself
    }
}

// The foveated frame in a texture of its own, with the pass that fills it: only the copy path needs it (Render + GetOutputTexture: zero-copy
// switched off, the benchmark). The streamer's path renders straight into the encoder's input (RenderTo), so the texture is made on first
// use: until the refactor after 1.5.4 every FFR made one at Initialize (one per shim slot and one for the generator) and never read it.
void FFR::EnsureIntermediate() {
    if (!mFoveated || mOptimizedTexture) {
        return;
    }
    auto fovVars = CalculateFoveationVars();
    mOptimizedTexture = CreateTexture(
        mDevice.Get(),
        fovVars.optimizedEyeWidth * 2,
        fovVars.optimizedEyeHeight,
        Settings::Instance().m_enableHdr ? DXGI_FORMAT_R16G16B16A16_FLOAT
                                         : (Settings::Instance().m_use10bitEncoder ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM)
    );
    std::vector<uint8_t> compressAxisAlignedShaderCSO(
        COMPRESS_AXIS_ALIGNED_CSO_PTR,
        COMPRESS_AXIS_ALIGNED_CSO_PTR + COMPRESS_AXIS_ALIGNED_CSO_LEN
    );
    auto compressAxisAlignedPipeline = RenderPipeline(mDevice.Get());
    compressAxisAlignedPipeline.Initialize(
        { mComposition.Get() },
        mQuadVertexShader.Get(),
        compressAxisAlignedShaderCSO,
        mOptimizedTexture.Get(),
        mFovBuffer.Get()
    );
    mPipelines.push_back(compressAxisAlignedPipeline);
}

void FFR::Render() {
    EnsureIntermediate();
    for (auto& p : mPipelines) {
        p.Render();
    }
}

ID3D11Texture2D* FFR::GetOutputTexture() {
    EnsureIntermediate();
    return mOptimizedTexture.Get();
}

// The foveation pass straight into a caller-owned texture (the encoder's input frame): no intermediate texture, no copy.
bool FFR::CanRenderDirect() const { return mFoveated; }

void FFR::GetFoveationVars(float out8[8]) const { memcpy(out8, mFovVars, sizeof mFovVars); }

void FFR::RenderTo(ID3D11Texture2D* target) {
    auto it = mDirect.find(target);
    if (it == mDirect.end()) {
        std::vector<uint8_t> cso(COMPRESS_AXIS_ALIGNED_CSO_PTR, COMPRESS_AXIS_ALIGNED_CSO_PTR + COMPRESS_AXIS_ALIGNED_CSO_LEN);
        d3d_render_utils::RenderPipeline p(mDevice.Get());
        p.Initialize({ mComposition.Get() }, mQuadVertexShader.Get(), cso, target, mFovBuffer.Get());
        it = mDirect.emplace(target, p).first;
    }
    it->second.Render();
}
