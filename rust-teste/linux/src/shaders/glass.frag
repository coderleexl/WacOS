// Optical model from WacOS rust-teste/shell/src/backdrop_rg.rs:
// snell_at / map_for / draw_piece / spec_for. Border light from comum/vidro.rs.
// The texture is a supplied backdrop. This shader does NOT capture the desktop.
in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_image;
uniform sampler2D u_snell;
uniform sampler2D u_noise;
uniform vec2 u_canvas;
uniform vec4 u_rect;
uniform vec2 u_cover;
uniform vec2 u_pan;
uniform vec4 u_tint;
uniform vec2 u_pointer;
uniform float u_radius;
uniform float u_refraction;
uniform float u_tint_strength;
uniform float u_opacity;
uniform float u_pixel;
uniform float u_border_strength;
uniform float u_specular;
uniform bool u_background;
uniform bool u_dark;
uniform bool u_chromatic;
uniform bool u_clear_border;
uniform bool u_tinted;
uniform bool u_native_frost;
uniform bool u_menu;
uniform bool u_menu_rim;
uniform vec4 u_menu_face;
// Shadow sigma/offset x/offset y/alpha, in logical points except alpha.
uniform vec4 u_menu_shadow;
uniform vec4 u_native_face;
uniform vec2 u_native_corner[43];

vec2 source_uv(vec2 screen_uv) {
    return (screen_uv - 0.5) * u_cover + 0.5 + u_pan;
}
vec3 sample_blur(vec2 screen_uv) {
    vec2 uv = source_uv(screen_uv);
    // The Gaussian output is an OpenGL framebuffer, whose texture rows have
    // the opposite origin from the source image upload.
    return texture(u_image, vec2(uv.x, 1.0 - uv.y)).rgb;
}
vec3 saturated(vec3 c) {
    return mix(vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))), c, 1.8);
}
vec3 sdf_normal(vec2 p, vec2 size, float radius) {
    vec2 centered = p - size * 0.5;
    vec2 q = abs(centered) - (size * 0.5 - radius);
    vec2 normal;
    float sdf;
    if (q.x > 0.0 && q.y > 0.0) {
        float len = length(q);
        sdf = len - radius;
        normal = len > 0.0 ? q / len : vec2(0.70710678);
    } else if (q.x > q.y) {
        sdf = q.x - radius;
        normal = vec2(1.0, 0.0);
    } else {
        sdf = q.y - radius;
        normal = vec2(0.0, 1.0);
    }
    normal *= mix(vec2(-1.0), vec2(1.0), greaterThanEqual(centered, vec2(0.0)));
    return vec3(sdf, normal);
}
float gradient_stop(float t) {
    if (t <= 0.45) return mix(1.0, 0.28, clamp(t / 0.45, 0.0, 1.0));
    return mix(0.28, 0.0, clamp((t - 0.45) / 0.55, 0.0, 1.0));
}
vec2 map_texel(vec2 index, vec2 size, float radius, float bezel, float maximum) {
    vec3 sn = sdf_normal(clamp(index, vec2(0.0), size - 1.0) + 0.5, size, radius);
    float t = clamp(-sn.x / bezel, 0.0, 1.0);
    float snell = texture(u_snell, vec2((t * 256.0 + 0.5) / 257.0, 0.5)).r;
    float scale = 2.0 * maximum + 2.0;
    return floor(clamp(0.5 - sn.yz * maximum * snell / scale, 0.0, 1.0) * 255.0 + 0.5) / 255.0;
}
vec2 displacement_map(vec2 local, float radius, float bezel, float maximum) {
    // draw_piece caches a map rounded up to 32 physical pixels, stretches it
    // to ceil(piece size), and linearly samples its quantized 8-bit texels.
    // Reproduce those four neighboring texels in GLSL, including high DPI.
    vec2 pixels = ceil(u_rect.zw / u_pixel);
    vec2 size = mix(pixels, ceil(pixels / 32.0) * 32.0, greaterThan(pixels, vec2(64.0)));
    vec2 coordinate = local / u_pixel * size / pixels - 0.5;
    vec2 index = floor(coordinate);
    vec2 f = fract(coordinate);
    radius /= u_pixel;
    bezel /= u_pixel;
    maximum /= u_pixel;
    vec2 a = map_texel(index, size, radius, bezel, maximum);
    vec2 b = map_texel(index + vec2(1.0, 0.0), size, radius, bezel, maximum);
    vec2 c = map_texel(index + vec2(0.0, 1.0), size, radius, bezel, maximum);
    vec2 d = map_texel(index + 1.0, size, radius, bezel, maximum);
    return (mix(mix(a, b, f.x), mix(c, d, f.x), f.y) - 0.5) * (2.0 * maximum + 2.0) * u_pixel;
}
float stroke_coverage(float distance, float inset) {
    // D2D's one-logical-pixel stroke, antialiased at the output pixel density.
    return clamp(0.5 + (0.5 - abs(distance - inset)) / u_pixel, 0.0, 1.0);
}
// Exact 43-point path used by comum/squircle.rs::perfil_sq, reflected into
// the nearest corner. Source geometry rounds the effective radius to 1/8 DIP.
float native_distance(vec2 local, vec2 size, float radius) {
    radius = floor(max(min(radius, min(size.x, size.y) / 3.2), 0.0) * 8.0 + 0.5) / 8.0;
    if (radius <= 0.0) return sdf_normal(local, size, 0.0).x;
    vec2 p = min(local, size - local);
    float extent = 1.6 * radius;
    if (p.x >= extent || p.y >= extent) return -min(p.x, p.y);
    float best = 1e20;
    float boundary_y = extent;
    for (int i = 0; i < 42; ++i) {
        vec2 a = u_native_corner[i] * radius;
        vec2 b = u_native_corner[i + 1] * radius;
        vec2 segment = b - a;
        float t = clamp(dot(p - a, segment) / max(dot(segment, segment), 1e-12), 0.0, 1.0);
        vec2 delta = p - (a + t * segment);
        best = min(best, dot(delta, delta));
        if (p.x <= a.x && p.x >= b.x) {
            boundary_y = mix(a.y, b.y, (a.x - p.x) / max(a.x - b.x, 1e-12));
        }
    }
    bool inside = p.x >= 0.0 && p.y >= boundary_y;
    return sqrt(best) * (inside ? -1.0 : 1.0);
}
float native_stroke(float distance) {
    return clamp(0.5 + (0.5 - abs(distance)) / u_pixel, 0.0, 1.0);
}
float native_rim_alpha(float t) {
    vec4 stops = u_dark ? vec4(0.34, 0.08, 0.05, 0.22) : vec4(0.95, 0.45, 0.35, 0.80);
    if (t < 0.25) return mix(stops.x, stops.y, t / 0.25);
    if (t < 0.75) return mix(stops.y, stops.z, (t - 0.25) / 0.5);
    return mix(stops.z, stops.w, (t - 0.75) / 0.25);
}
vec4 native_frost(vec2 local, vec2 screen_uv) {
    // Native Composition frost is sigma16 physical pixels, saturation1.65.
    // HostBackdropBrush is opaque; it is supplied by the caller, not captured here.
    vec3 backdrop = sample_blur(screen_uv);
    float luminance = dot(backdrop, vec3(0.213, 0.715, 0.072));
    vec3 color = clamp(mix(vec3(luminance), backdrop, 1.65), 0.0, 1.0);
    color = mix(color, u_native_face.rgb, u_native_face.a);
    color = mix(color, u_tint.rgb, clamp(u_tint.a, 0.0, 1.0));
    color = mix(color, vec3(1.0), u_dark ? 0.03 : 0.10);
    float distance = native_distance(local, u_rect.zw, u_radius);
    float coverage = clamp(0.5 - distance / u_pixel, 0.0, 1.0);
    vec4 result = vec4(color * coverage, coverage);

    // panel(): one-point inset white path, diagonal four-stop gradient, then
    // one-point outside black path. Each is a distinct source-over operation.
    float inner = native_stroke(native_distance(local - 0.5, u_rect.zw - 1.0, u_radius - 0.5));
    float along = clamp(dot(local, u_rect.zw) / dot(u_rect.zw, u_rect.zw), 0.0, 1.0);
    float a = inner * native_rim_alpha(along);
    result = vec4(vec3(a) + result.rgb * (1.0 - a), a + result.a * (1.0 - a));
    float outer = native_stroke(native_distance(local + 0.5, u_rect.zw + 1.0, u_radius + 0.5));
    a = outer * (u_dark ? 0.40 : 0.08);
    result = vec4(result.rgb * (1.0 - a), a + result.a * (1.0 - a));
    return result * u_opacity;
}

float normal_cdf(float x) {
    // Abramowitz-Stegun erf approximation, max error < 1.5e-7.
    float z = abs(x) * 0.70710678118;
    float t = 1.0 / (1.0 + 0.3275911 * z);
    float e = 1.0 - (((((1.061405429*t - 1.453152027)*t) + 1.421413741)*t
        - 0.284496736)*t + 0.254829592)*t*exp(-z*z);
    return 0.5 * (1.0 + (x < 0.0 ? -e : e));
}
float menu_shadow(vec2 local, float radius) {
    float sigma = max(u_menu_shadow.x, 0.01);
    vec2 p = local - u_menu_shadow.yz;
    float weighted = 0.0;
    float total = 0.0;
    // Integrate the Gaussian over horizontal spans of the source rounded
    // rectangle. Unlike an SDF falloff this preserves rounded-corner mass.
    for (int i = 0; i < 48; ++i) {
        float d = (float(i) + 0.5) / 48.0 * 6.0 - 3.0;
        float weight = exp(-0.5 * d * d);
        float y = p.y + d * sigma;
        total += weight;
        if (y < 0.0 || y > u_rect.w) continue;
        float corner = max(radius - min(y, u_rect.w - y), 0.0);
        float inset = radius - sqrt(max(radius*radius - corner*corner, 0.0));
        weighted += weight * (normal_cdf((u_rect.z - inset - p.x) / sigma)
            - normal_cdf((inset - p.x) / sigma));
    }
    return weighted / total * u_menu_shadow.w;
}
vec4 menu_card(vec2 local, vec2 screen_uv) {
    float radius = min(u_radius, min(u_rect.z, u_rect.w) * 0.5);
    float signed_distance = sdf_normal(local, u_rect.zw, radius).x;
    float coverage = clamp(0.5 - signed_distance / u_pixel, 0.0, 1.0);
    float shadow = coverage < 1.0 ? menu_shadow(local, radius) : 0.0;
    vec3 color = mix(sample_blur(screen_uv), u_menu_face.rgb, u_menu_face.a);
    float distance = max(-signed_distance, 0.0);
    if (u_menu_rim) {
        // comum::vidro::borda(... dark, 1, false, 1, -1, -1), without
        // Shell refraction, grain, saturation or the native sidebar sheen.
        color = mix(color, vec3(0.0), (u_dark ? 0.30 : 0.10) * stroke_coverage(distance, 0.5));
        vec2 direction = vec2(0.70710678);
        float span = (min(u_rect.z,u_rect.w)*0.5 + max(u_rect.z,u_rect.w)*0.18) / sqrt(2.0);
        float lit = gradient_stop(dot(local, direction) / span);
        float back = gradient_stop(dot(local-u_rect.zw, -direction) / span);
        float gain = u_dark ? 0.75 : 0.95;
        for (int i=0; i<2; ++i) {
            float stroke = stroke_coverage(distance, 1.0+float(i));
            float a = i==0 ? 0.85 : 0.10;
            color = mix(color,vec3(1.0),clamp(a*0.42*gain*lit,0.0,1.0)*stroke);
            color = mix(color,vec3(1.0),clamp(a*0.20*gain*back,0.0,1.0)*stroke);
        }
        color = mix(color, vec3(1.0), (u_dark ? 0.16 : 0.22) * stroke_coverage(distance, 1.0));
    }
    return vec4(color * coverage, coverage + shadow * (1.0-coverage)) * u_opacity;
}
void main() {
    vec2 local = u_menu ? v_uv*(u_rect.zw+48.0)-24.0
        : (u_native_frost ? v_uv * (u_rect.zw + 2.0) - 1.0 : v_uv * u_rect.zw);
    vec2 screen_uv = (u_rect.xy + local) / u_canvas;
    if (u_background) {
        out_color = texture(u_image, source_uv(screen_uv));
        return;
    }
    if (u_menu) {
        out_color = menu_card(local, screen_uv);
        return;
    }
    if (u_native_frost) {
        out_color = native_frost(local, screen_uv);
        return;
    }
    float radius = min(u_radius, min(u_rect.z, u_rect.w) * 0.5);
    vec3 sn = sdf_normal(local, u_rect.zw, radius);
    // Reject fragments whose entire 1x1 pixel footprint lies outside the shape.
    if (sn.x > 0.75 * u_pixel) discard;
    float short_side = min(u_rect.z, u_rect.w);
    float bezel = clamp(short_side * 0.25, 4.0, 20.0);
    float maximum = min(short_side * 0.8, 60.0) * (0.4 + clamp(u_refraction, 0.0, 1.0));
    vec2 displacement = displacement_map(local, radius, bezel, maximum) / u_canvas;
    float dispersion = u_chromatic ? 0.10 : 0.0;
    vec3 red = saturated(sample_blur(screen_uv + displacement * (1.0 + dispersion)));
    vec3 green = saturated(sample_blur(screen_uv + displacement));
    vec3 blue = saturated(sample_blur(screen_uv + displacement * (1.0 - dispersion)));
    vec3 base_color = vec3(red.r, green.g, blue.b);
    base_color = mix(base_color, u_tint.rgb, u_tint.a);
    base_color = mix(base_color, vec3(1.0), 0.05 * min(2.0 * u_tint_strength, 1.0));
    base_color = mix(base_color, texture(u_noise, local / (128.0 * u_pixel)).rgb, 0.025);

    // comum/vidro.rs corner gradients; pointer coordinates are relative [0,1].
    vec2 direction = vec2(0.70710678);
    vec2 start = vec2(0.0);
    if (u_pointer.x >= 0.0 && u_pointer.y >= 0.0) {
        vec2 delta = (u_pointer - 0.5) * u_rect.zw;
        if (length(delta) > 0.5) direction = -normalize(delta);
        start = u_rect.zw * 0.5 - direction * u_rect.zw * 0.5;
    }
    float span = (short_side * 0.5 + max(u_rect.z, u_rect.w) * 0.18) / sqrt(2.0);
    float lit = gradient_stop(dot(local - start, direction) / span);
    float back = gradient_stop(dot(local - (u_rect.zw - start), -direction) / span);
    float gain = (u_dark ? 0.75 : 0.95) * u_border_strength * u_specular;
    float dark_line = (u_dark ? 0.30 : 0.10) * u_border_strength;
    float ambient = u_clear_border ? (u_dark ? 0.24 : 0.42) : (u_dark ? 0.16 : 0.22);
    float ambient_alpha = clamp(ambient * u_border_strength, 0.0, 1.0);
    float band = clamp(short_side * 0.08, 2.0, 6.0);
    float spec_gain = u_dark ? 0.80 : 0.85;

    // 4x4 subpixel integration in the outer border band eliminates 1x-DPI
    // aliasing from the steep 0.55px specular rim and 1px border strokes on
    // curved corners while leaving interior pixels on the single-sample path.
    if (sn.x > -(2.5 + u_pixel)) {
        vec3 sum_color = vec3(0.0);
        float sum_cov = 0.0;
        for (int sy = 0; sy < 4; ++sy) {
            float oy = ((float(sy) + 0.5) * 0.25 - 0.5) * u_pixel;
            for (int sx = 0; sx < 4; ++sx) {
                float ox = ((float(sx) + 0.5) * 0.25 - 0.5) * u_pixel;
                vec3 sn_s = sdf_normal(local + vec2(ox, oy), u_rect.zw, radius);
                if (sn_s.x >= 0.0) continue;
                float d = -sn_s.x;
                vec3 c = base_color;
                if (!u_tinted && d <= band) {
                    float soft = pow(max(1.0 - d / band, 0.0), 3.0);
                    float edge = 0.8 * exp(-d / 0.55) + 0.16 * soft;
                    float angle = -sn_s.z;
                    float angular = 0.04 + 0.85 * pow(max(angle, 0.0), 2.0) + pow(max(-angle, 0.0), 2.0);
                    float spec = clamp(edge * angular * spec_gain, 0.0, 1.0);
                    c = mix(c, vec3(1.0), spec);
                }
                if (!u_clear_border && d <= 1.0) {
                    c = mix(c, vec3(0.0), clamp(dark_line, 0.0, 1.0));
                }
                if (abs(d - 1.0) <= 0.5) {
                    c = mix(c, vec3(1.0), clamp(0.85 * 0.42 * gain * lit, 0.0, 1.0));
                    c = mix(c, vec3(1.0), clamp(0.85 * 0.20 * gain * back, 0.0, 1.0));
                    c = mix(c, vec3(1.0), ambient_alpha);
                }
                if (abs(d - 2.0) <= 0.5) {
                    c = mix(c, vec3(1.0), clamp(0.10 * 0.42 * gain * lit, 0.0, 1.0));
                    c = mix(c, vec3(1.0), clamp(0.10 * 0.20 * gain * back, 0.0, 1.0));
                }
                sum_color += clamp(c, 0.0, 1.0);
                sum_cov += 1.0;
            }
        }
        if (sum_cov <= 0.0) discard;
        out_color = vec4(sum_color * (u_opacity / 16.0), sum_cov * (u_opacity / 16.0));
        return;
    }

    float distance = max(-sn.x, 0.0);
    vec3 color = base_color;
    // Original spec_for directional thin highlight, with the bottom a little
    // stronger. Evaluated per fragment instead of a CPU-generated bitmap.
    float soft = pow(max(1.0 - distance / band, 0.0), 3.0);
    float edge = 0.8 * exp(-distance / 0.55) + 0.16 * soft;
    float angle = -sn.z;
    float angular = 0.04 + 0.85 * pow(max(angle, 0.0), 2.0) + pow(max(-angle, 0.0), 2.0);
    // draw_piece adds spec_for only to untinted pieces; tinted panels receive
    // their border from comum/vidro.rs instead, avoiding doubled highlights.
    float spec = u_tinted || distance > band ? 0.0 : edge * angular * spec_gain;
    spec = floor(clamp(spec, 0.0, 1.0) * 255.0 + 0.5) / 255.0;
    color = mix(color, vec3(1.0), spec);
    float alpha = u_opacity;
    out_color = vec4(clamp(color, 0.0, 1.0) * alpha, alpha);
}
