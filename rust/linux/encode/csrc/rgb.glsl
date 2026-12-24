// Sampling, transfer functions and overlays shared by image and buffer outputs.
// BT.2100 HLG follows the host's color.hlsl reference, adapted from Foundation
// Sunshine (AlkaidLab/foundation-sunshine 880f1ef, Foundation Sunshine authors, GPL-3.0).
layout(binding = 2, std430) readonly buffer Layers { uint rgba[]; };
layout(push_constant) uniform Parameters {
	vec4 luma, cb, cr;  // rows of the matrix, then what is added, in codes
	vec2 texel;         // one pixel of the target in the source's coordinates
	float code;
	uint pitch, height, width;
	vec2 origin;
	float white;
	uint flags;
	ivec2 cursorAt;
	uvec2 cursorSize;
	ivec2 menuAt;
	uvec2 menuSize;
	uint scale, visible;
} p;

// Source PQ, target PQ, HLG, BT.2020 SDR, compress highlights, pointer, panel, letterbox.
const uint PQ_IN = 1u, PQ_OUT = 2u, HLG = 4u, WIDE_SDR = 8u, TONE_MAP = 16u;
const uint CURSOR = 32u, MENU = 64u, BARS = 128u;

vec3 linear709(vec3 v)
{
	return mix(pow((v + .055) / 1.055, vec3(2.4)), v / 12.92, lessThanEqual(v, vec3(.04045)));
}
vec3 to2020(vec3 v)
{
	return v * mat3(.627404, .329283, .043313, .069097, .919540, .011362, .016391, .088013, .895595);
}
// SMPTE ST 2084 absolute display light, in nits.
vec3 nits(vec3 v)
{
	vec3 q = pow(v, vec3(1. / 78.84375));
	return 10000. * pow(max(q - .8359375, 0.) / (18.8515625 - 18.6875 * q), vec3(1. / .1593017578125));
}
vec3 encodeLight(vec3 light)
{
	if ((p.flags & PQ_OUT) != 0u) {
		vec3 q = pow(light / 10000., vec3(.1593017578125));
		return pow((.8359375 + 18.8515625 * q) / (1. + 18.6875 * q), vec3(78.84375));
	}
	if ((p.flags & HLG) != 0u) {
		// BT.2100 reference display at 1000 nits, system gamma 1.2.
		vec3 display = light / 1000.;
		vec3 scene = display * pow(max(dot(display, vec3(.2627, .6780, .0593)), 1e-6), -1. / 6.);
		return mix(.17883277 * log(max(12. * scene - .28466892, 1e-6)) + .55991073,
		           sqrt(3. * scene), lessThanEqual(scene, vec3(1. / 12.)));
	}
	vec3 v = light / p.white;
	if ((p.flags & WIDE_SDR) != 0u)
		return mix(1.099 * pow(v, vec3(.45)) - .099, 4.5 * v, lessThan(v, vec3(.018)));
	v = max(v * mat3(1.660491, -.587641, -.072850, -.124550, 1.1329, -.008349,
	                  -.018151, -.100579, 1.11873), 0.);
	if ((p.flags & TONE_MAP) != 0u)
		v = mix(1. - .25 * exp(-4. * max(v - .75, 0.)), v, lessThanEqual(v, vec3(.75)));
	return min(mix(1.055 * pow(v, vec3(1. / 2.4)) - .055, 12.92 * v, lessThanEqual(v, vec3(.0031308))), 1.);
}
vec3 rgb(vec2 at)
{
	vec2 uv = (at - p.origin) * p.texel;
	vec3 v = textureLod(source, uv, 0.).rgb;
	if (p.flags == 0u) return v;
	bool hdr = (p.flags & PQ_IN) != 0u;
	if ((p.flags & BARS) != 0u && (any(lessThan(uv, vec2(0.))) || any(greaterThanEqual(uv, vec2(1.)))))
		v = vec3(0.);
	if ((p.flags & MENU) != 0u) {
		uvec2 xy = uvec2(ivec2(at) - p.menuAt) / p.scale;
		if (all(lessThan(xy, p.menuSize))) {
			v = unpackUnorm4x8(rgba[xy.y * p.menuSize.x + xy.x]).rgb;
			hdr = false;
		}
	}
	vec4 arrow = vec4(0.);
	if ((p.flags & CURSOR) != 0u && all(greaterThanEqual(uv, vec2(0.))) && all(lessThan(uv, vec2(1.)))) {
		uvec2 xy = uvec2(ivec2(uv * textureSize(source, 0)) - p.cursorAt);
		if (all(lessThan(xy, p.cursorSize)))
			arrow = unpackUnorm4x8(rgba[p.menuSize.x * p.menuSize.y + xy.y * p.cursorSize.x + xy.x]);
	}
	if (!hdr && (p.flags & (PQ_OUT | HLG | WIDE_SDR)) == 0u) return mix(v, arrow.rgb, arrow.a);
	if (hdr && (p.flags & PQ_OUT) != 0u && arrow.a == 0.) return v;
	vec3 light = hdr ? nits(v) : to2020(linear709(v)) * p.white;
	if (arrow.a > 0.) light = mix(light, to2020(linear709(arrow.rgb)) * p.white, arrow.a);
	return encodeLight(light);
}
