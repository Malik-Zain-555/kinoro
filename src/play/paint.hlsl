cbuffer Screen : register(b0) { float2 size; float2 unused; };

struct In { float2 pos : POSITION; float2 uv : TEXCOORD; float4 color : COLOR; };
struct Out { float4 pos : SV_POSITION; float2 uv : TEXCOORD; float4 color : COLOR; };

Out vertex(In i) {
    Out o;
    o.pos = float4(2 * i.pos.x / size.x - 1, 1 - 2 * i.pos.y / size.y, 0, 1);
    o.uv = i.uv;
    o.color = i.color;
    return o;
}

SamplerState smooth_ : register(s0);
Texture2D image : register(t0);

float4 flat(Out i) : SV_TARGET { return i.color * image.Sample(smooth_, i.uv); }

// ---- pictures from a video

// Decoders keep many pictures in one texture, and the view picks one of them.
Texture2DArray<float> luma : register(t0);
Texture2DArray<float2> chroma : register(t1);

cbuffer Look : register(b0) {
    float4 red, green, blue; // what to multiply Y, U, V and 1 with
    float2 used;             // the part of the texture with the picture
    float curve;             // 0 normal, 1 PQ, 2 HLG
    float wide;              // colours beyond the usual ones
};

float3 rgb_at(float2 uv) {
    float4 yuv = float4(luma.Sample(smooth_, float3(uv, 0)), chroma.Sample(smooth_, float3(uv, 0)), 1);
    return float3(dot(red, yuv), dot(green, yuv), dot(blue, yuv));
}

// High dynamic range on a normal screen: to light, 1 being the white of a page, then fit the bright parts in.
float3 fit(float3 c) {
    c = saturate(c);
    if (curve < 1.5) {
        float3 p = pow(c, 1 / 78.84375);
        c = pow(max(p - 0.8359375, 0) / (18.8515625 - 18.6875 * p), 1 / 0.1593017578) * 10000 / 203;
    } else {
        c = c <= 0.5 ? c * c / 3 : (exp((c - 0.55991073) / 0.17883277) + 0.28466892) / 12;
        c = c * pow(max(dot(c, float3(0.2627, 0.678, 0.0593)), 1e-6), 0.2) * 1000 / 203;
    }
    if (wide > 0.5)
        c = max(float3(dot(c, float3(1.6605, -0.5876, -0.0728)), dot(c, float3(-0.1246, 1.1329, -0.0083)), dot(c, float3(-0.0182, -0.1006, 1.1187))), 0);
    // Up to half of white nothing changes. The rest, up to 1000 nits, is bent into what is left.
    const float k = 0.5, peak = 1000.0 / 203, a = 0.1274;
    float top = max(max(c.r, max(c.g, c.b)), 1e-5);
    float x = saturate((top - k) / (peak - k));
    float less = top <= k ? top : k + (1 - k) * x * (1 + a) / (x + a);
    return pow(saturate(c * less / top), 1 / 2.2);
}

float4 video(Out i) : SV_TARGET {
    // Between the middle of the first and the last pixel, or the edge takes colour from outside.
    float w, h, n;
    luma.GetDimensions(w, h, n);
    float2 last = used - 1 / float2(w, h);
    float2 uv = clamp(i.uv * used, 1 / float2(w, h), last);
    // A picture shown small is made of more than one pixel for each on the screen.
    float2 x = ddx(uv) * 0.25, y = ddy(uv) * 0.25;
    float3 c;
    if (max(length(x * float2(w, h)), length(y * float2(w, h))) > 0.3)
        c = (rgb_at(uv + x + y) + rgb_at(uv + x - y) + rgb_at(uv - x + y) + rgb_at(uv - x - y)) / 4;
    else
        c = rgb_at(uv);
    if (curve > 0.5) c = fit(c);
    return float4(saturate(c), 1) * i.color;
}
