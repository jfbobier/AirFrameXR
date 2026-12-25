#include "FFR.h"

#include <cmath>

#include "alvr_server/Settings.h"
#include "alvr_server/Utils.h"
#include "alvr_server/bindings.h"

using Microsoft::WRL::ComPtr;
using namespace d3d_render_utils;

namespace {

struct WarpAxis {
    uint32_t pixels;
    float ratio, center, shift, edgeRatio;
};

// Preserve the float intermediates and double alignment of the C++ encoder.
inline WarpAxis warpAxis(float n, float size, float shift, float edgeRatio) {
    const double step = 2.0 * edgeRatio;
    const float edge = n - size * n;
    const float center = 1.0 - std::ceil(edge / step) * step / n;
    const float aligned = n - center * n;
    const float offset = aligned > 0 ? std::ceil(shift * aligned / step) * step / aligned : 0.f;
    const float scale = center + (1.0 - center) / edgeRatio;
    const float length = scale * n;
    const auto pixels = static_cast<uint32_t>(std::ceil(length / 32.f)) * 32;
    return {pixels, length / pixels, center, offset, edgeRatio};
}
}

WarpGeometry FFR::Geometry() {
    const auto& s = Settings::Instance();
    const uint32_t w = s.m_renderWidth / 2, h = s.m_renderHeight;
    const auto x = warpAxis((float)w, s.m_foveationCenterSizeX, s.m_foveationCenterShiftX, s.m_foveationEdgeRatioX);
    const auto y = warpAxis((float)h, s.m_foveationCenterSizeY, s.m_foveationCenterShiftY, s.m_foveationEdgeRatioY);
    return {w, h, x.pixels, y.pixels, {x.ratio, y.ratio}, {x.center, y.center},
            {x.shift, y.shift}, {x.edgeRatio, y.edgeRatio}};
}

FFR::FFR(ID3D11Device* device, ID3D11Texture2D* source) : mDevice(device), mComposition(source) {
    auto geometry = Geometry();
    mFovBuffer = CreateBuffer(device, geometry);
    std::vector<uint8_t> cso(QUAD_SHADER_CSO_PTR, QUAD_SHADER_CSO_PTR + QUAD_SHADER_CSO_LEN);
    mQuadVertexShader = CreateVertexShader(device, cso);
}

// Only the benchmark and the copy fallback need an intermediate texture.
ID3D11Texture2D* FFR::GetOutputTexture() {
    if (!mOptimizedTexture) {
        const auto g = Geometry();
        const auto& s = Settings::Instance();
        mOptimizedTexture = CreateTexture(mDevice.Get(), g.optW * 2, g.optH,
            s.m_enableHdr ? DXGI_FORMAT_R16G16B16A16_FLOAT :
            s.m_use10bitEncoder ? DXGI_FORMAT_R10G10B10A2_UNORM : DXGI_FORMAT_R8G8B8A8_UNORM);
    }
    return mOptimizedTexture.Get();
}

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
