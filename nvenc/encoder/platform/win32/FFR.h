#pragma once
#include <map>

#include "d3d-render-utils/RenderPipeline.h"

// Constant buffer layout in FoveatedRendering.hlsli. Shared by the pass,
// encoded size query, QP map and quality benchmark.
struct WarpGeometry {
    uint32_t width, height, optW, optH;
    float eyeRatio[2], centerSize[2], centerShift[2], edgeRatio[2];
};

class FFR {
public:
    static WarpGeometry Geometry();
    FFR(ID3D11Device* device, ID3D11Texture2D* source);
    ID3D11Texture2D* Source() const { return mComposition.Get(); }
    ID3D11Texture2D* GetOutputTexture();
    void RenderTo(ID3D11Texture2D* target);

private:
    Microsoft::WRL::ComPtr<ID3D11Device> mDevice;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> mOptimizedTexture;
    Microsoft::WRL::ComPtr<ID3D11VertexShader> mQuadVertexShader;

    Microsoft::WRL::ComPtr<ID3D11Buffer> mFovBuffer;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> mComposition;
    std::map<ID3D11Texture2D*, d3d_render_utils::RenderPipeline> mDirect;
};
