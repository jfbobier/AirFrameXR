#include "FoveatedRendering.hlsli"

Texture2D<float4> compositionTexture;
SamplerState trilinearSampler;

float4 main(float2 uv : TEXCOORD0) : SV_Target {
    bool right = uv.x > 0.5;
    float2 e = saturate(TextureToEyeUV(uv, right) / eyeSizeRatio);
    float2 lo = 0.5 * (1 - centerSize) * (1 + centerShift);
    float2 hi = lo + centerSize;
    // Unit slope in source pixels. Only the edges need a quadratic correction.
    float2 p = lo + (e * (1 + (edgeRatio - 1) * centerSize) - lo) / edgeRatio;
    float2 d = p - clamp(p, lo, hi);
    float2 side = max(d < 0 ? lo : 1 - hi, 1e-7);
    float2 source = p + edgeRatio * (edgeRatio - 1) * d * abs(d) / side;
    float2 inset = 0.5 / float2(targetResolution);
    return compositionTexture.Sample(trilinearSampler, EyeToTextureUV(clamp(source, inset, 1 - inset), right));
}
