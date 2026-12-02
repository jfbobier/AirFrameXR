#pragma once
#include <map>

#include "d3d-render-utils/RenderPipeline.h"

class FFR {
public:
    FFR(ID3D11Device* device);
    void Initialize(ID3D11Texture2D* compositionTexture);
    void Render();
    void GetOptimizedResolution(uint32_t* width, uint32_t* height);
    ID3D11Texture2D* GetOutputTexture();
    bool CanRenderDirect() const;
    void RenderTo(ID3D11Texture2D* target);
    // The eight numbers this pass's shader was given at Initialize (FoveatedRendering.hlsli FoveationVars, the aligned values): eyeSizeRatio x y,
    // centerSize x y, centerShift x y, edgeRatio x y. For frame generation's direct output (framegen.cpp PSOutFov), which draws its picture in
    // the foveated layout with the same mapping instead of handing a full-size picture to this pass.
    void GetFoveationVars(float out8[8]) const;

private:
    Microsoft::WRL::ComPtr<ID3D11Device> mDevice;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> mOptimizedTexture;
    Microsoft::WRL::ComPtr<ID3D11VertexShader> mQuadVertexShader;

    void EnsureIntermediate();
    bool mFoveated = false;   // foveated encoding was on at Initialize
    float mFovVars[8] = {};   // GetFoveationVars

    std::vector<d3d_render_utils::RenderPipeline> mPipelines;
    Microsoft::WRL::ComPtr<ID3D11Buffer> mFovBuffer;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> mComposition;
    std::map<ID3D11Texture2D*, d3d_render_utils::RenderPipeline> mDirect;
};
