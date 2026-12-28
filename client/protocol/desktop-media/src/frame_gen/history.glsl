// The D3D11 and Android Vulkan draws see both the shifted picture and the motion search.
// 'hud' in passes.hlsl keeps a pair of mean lumas per cell. Recover only the strip the
// preceding picture really covered, leaving chroma and the vignette to the ordinary fill.
#ifdef FRAME_GEN
#define vec2 float2
#define vec4 float4
#define historyRead(tex, uv) tex.SampleLevel(motionSampler, uv, 0)
bool frameWarpHud(float2 q, float2 size);
bool historyHud(float2 p) { return frameWarpHud(p, float2(1, 1)); }
#else
#define historyRead(tex, uv) textureLod(tex, uv, 0.0)
bool historyHud(vec2 p) {
#ifdef FRAME_WARP
    return frameWarp.shift.z > 0.5 && textureLod(u_hud, p, 0.0).r > 0.5;
#else
    return pc.warp.z > 0.5 && textureLod(uHud, p, 0.0).r > 0.5;
#endif
}
#endif

float historyMargin(vec2 p) {
    vec2 inset = min(p, 1.0 - p);
    return min(inset.x, inset.y);
}

float historyError(vec2 here, vec2 prior) {
    if (historyMargin(prior) <= 0.0 || historyHud(here) || historyHud(prior)) return 1.0;
    vec4 a = historyRead(stillTex, here * frameGenGrid.zw);
    vec4 b = historyRead(stillTex, prior * frameGenGrid.zw);
    if (a.w > 0.0 || b.w > 0.0) return 1.0;
    return abs(a.y - b.z);
}

// 'p' is where the turn would sample before reflection. A positive margin there
// needs no fill. A nonpositive one in the preceding picture has no history.
float historyLuma(vec2 p, vec2 reflected) {
    float outside = -historyMargin(p);
    if (outside <= 0.0 || frameGen.x <= 0.0) return 0.0;
#ifdef FRAME_GEN
    uint w, h;
    stillTex.GetDimensions(w, h);
    vec2 cells = vec2(w, h) * frameGenGrid.zw;
#else
    vec2 cells = vec2(textureSize(stillTex, 0)) * frameGenGrid.zw;
#endif
    vec2 cell = 1.0 / cells;
    vec2 edge = clamp(p, cell, 1.0 - cell);
    vec4 motion = historyRead(motionTex, edge * frameGenGrid.xy);
    // 'finish' marks a camera-subtracted xy by biasing its full motion in zw.
    vec2 full = motion.z > 1.0 ? (motion.zw - vec2(4.0, 0.0)) / 16.0 : motion.xy;
    vec2 residual = motion.z > 1.0 ? motion.xy : motion.zw;
    // A clipped search vector no longer locates the previous pixel.
    if (motion.z > 1.0 && max(abs(full.x), abs(full.y)) >= 0.125) return 0.0;
    vec2 prior = p - full;
    float margin = historyMargin(prior);
    if (margin <= 0.0 || length(residual * cells) > 1.0 || historyHud(prior)) return 0.0;

    // Require agreement across the overlap, including a second point two cells
    // farther inside. A cut, moving foreground or stale history leaves the fill alone.
    vec2 inner = clamp(p, 3.0 * cell, 1.0 - 3.0 * cell);
    float error = max(historyError(edge, edge - full), historyError(inner, inner - full));
    if (error >= 0.06) return 0.0;
    vec4 old = historyRead(stillTex, prior * frameGenGrid.zw);
    vec4 now = historyRead(stillTex, reflected * frameGenGrid.zw);
    if (old.w > 0.0 || now.w > 0.0) return 0.0;
    float blend = smoothstep(0.0, 0.005, min(outside, margin)) * (1.0 - smoothstep(0.02, 0.06, error));
    return blend * clamp(old.z - now.y, -0.10, 0.10);
}
#undef historyRead
#ifdef FRAME_GEN
#undef vec2
#undef vec4
#endif
