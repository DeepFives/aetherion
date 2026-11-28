#version 100
/* water.glsl — Aetherion bioluminescent water shader (ADR-0003)
 *
 * Receives the 200×112 wave grid as a luminance texture and renders
 * cyan/teal/indigo interference patterns with refraction highlights
 * over the pitch-black background #04070D.
 *
 * Uniform contract:
 *   u_heights    — sampler2D, R (red channel) = normalised height in [-1, 1]
 *   u_time       — float, elapsed seconds (drives shimmer)
 *   u_resolution — vec2, canvas width × height in pixels
 *   u_max_height — float, normalisation ceiling for the height texture
 *
 * Target GLSL: version 100 (ES 2.0 / miniquad default).
 */

#ifdef GL_ES
precision mediump float;
#endif

varying vec2 v_uv;
varying vec4 v_color;

uniform sampler2D u_heights;
uniform float     u_time;
uniform vec2      u_resolution;
uniform float     u_max_height;

/* ── Background colour (#04070D in linear space) ─────────────────────── */
const vec3 BG = vec3(0.0157, 0.0275, 0.051);

/* ── Bioluminescent palette ──────────────────────────────────────────── */
/* Deep indigo (low amplitude). */
const vec3 C_INDIGO = vec3(0.08, 0.04, 0.35);
/* Teal (mid amplitude). */
const vec3 C_TEAL   = vec3(0.00, 0.55, 0.60);
/* Bright cyan (high amplitude / crest). */
const vec3 C_CYAN   = vec3(0.10, 0.95, 1.00);
/* White-hot highlight at the wavefront peak. */
const vec3 C_WHITE  = vec3(0.90, 1.00, 1.00);

/* ── Helper: sample height at a UV coordinate ────────────────────────── */
float sampleH(vec2 uv) {
    /* Red channel stores the normalised height; remap from [0,1] to [-1,1]. */
    float raw = texture2D(u_heights, uv).r;
    return raw * 2.0 - 1.0;
}

/* ── Approximate surface normal from finite differences ─────────────── */
vec3 surfaceNormal(vec2 uv) {
    vec2 eps = vec2(1.0 / 200.0, 1.0 / 112.0);
    float hL = sampleH(uv - vec2(eps.x, 0.0));
    float hR = sampleH(uv + vec2(eps.x, 0.0));
    float hD = sampleH(uv - vec2(0.0, eps.y));
    float hU = sampleH(uv + vec2(0.0, eps.y));
    /* Scale tangent vectors so the normal reflects the grid cell aspect ratio. */
    vec3 n = normalize(vec3(hL - hR, hD - hU, 0.5));
    return n;
}

/* ── Shimmer: adds a subtle high-frequency glitter to crests ─────────── */
float shimmer(vec2 uv, float h) {
    /* Two overlapping sine waves at different angles give a Lissajous glitter. */
    float a = sin(uv.x * 180.0 + u_time * 2.3) * 0.5 + 0.5;
    float b = sin(uv.y * 240.0 - u_time * 1.7) * 0.5 + 0.5;
    return a * b * clamp(h * 2.0, 0.0, 1.0);
}

void main() {
    vec2 uv = v_uv;

    /* ── Sample height ──────────────────────────────────────────────── */
    float h = sampleH(uv);

    /* ── Refraction: offset sampling direction by surface normal ───── */
    vec3  n       = surfaceNormal(uv);
    float refStr  = 0.012;                    /* refraction strength */
    vec2  refUV   = uv + n.xy * refStr * abs(h);
    float hRef    = sampleH(clamp(refUV, vec2(0.0), vec2(1.0)));

    /* Use the refracted height for colour, raw height for effects. */
    float hVis = mix(h, hRef, 0.5);

    /* ── Map height → bioluminescent colour ────────────────────────── */
    /* Positive heights → energy / brightness; negative → trough shadow. */
    float positive = clamp(hVis, 0.0, 1.0);
    float negative = clamp(-hVis, 0.0, 1.0);

    /* Three-stop gradient: indigo → teal → cyan → white. */
    vec3 col;
    if (positive < 0.33) {
        col = mix(BG, C_INDIGO, positive / 0.33);
    } else if (positive < 0.66) {
        col = mix(C_INDIGO, C_TEAL, (positive - 0.33) / 0.33);
    } else {
        col = mix(C_TEAL, C_CYAN, (positive - 0.66) / 0.34);
    }

    /* Bright crest flash when height > 0.9. */
    float crestFactor = smoothstep(0.85, 1.0, positive);
    col = mix(col, C_WHITE, crestFactor * 0.6);

    /* Trough: darken toward background. */
    col = mix(col, BG * 0.3, negative * 0.7);

    /* ── Specular highlight (Phong-like from a point above-centre) ── */
    vec3  lightDir = normalize(vec3(0.3, -0.5, 1.5));
    float spec     = pow(max(dot(n, lightDir), 0.0), 8.0);
    col += C_CYAN * spec * 0.25 * positive;

    /* ── Shimmer on crests ───────────────────────────────────────────── */
    float shim = shimmer(uv, positive);
    col += C_WHITE * shim * 0.15;

    /* ── Glow: radial bloom around high-amplitude areas ─────────────── */
    /* Sample 4 neighbours; average gives a cheap local bloom. */
    vec2 step = vec2(2.0 / 200.0, 2.0 / 112.0);
    float hN  = sampleH(uv + vec2( 0.0,  step.y));
    float hS  = sampleH(uv + vec2( 0.0, -step.y));
    float hE  = sampleH(uv + vec2( step.x, 0.0));
    float hW  = sampleH(uv + vec2(-step.x, 0.0));
    float neighbourhood = (hN + hS + hE + hW) * 0.25;
    float glowFactor = clamp(neighbourhood * 0.5, 0.0, 1.0);
    col += C_TEAL * glowFactor * 0.18;

    /* ── Final alpha: fully opaque ───────────────────────────────────── */
    gl_FragColor = vec4(col, 1.0);
}
