in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_scene;
uniform sampler2D u_blur;
uniform vec2 u_screen_points;
uniform float u_pixels_per_point;
uniform float u_top;
uniform float u_band;
uniform vec4 u_fade;
uniform bool u_clip_enabled;
uniform vec4 u_clip;
uniform float u_radius;

vec4 over(vec4 foreground, vec4 background) {
    return foreground + background * (1.0 - foreground.a);
}

void main() {
    vec2 point = vec2(v_uv.x, 1.0 - v_uv.y) * u_screen_points;
    float sharp_weight = 1.0;
    float blur_weight = 0.0;
    float fade_weight = 0.0;
    if (u_band > 0.0) {
        float t = (point.y - u_top) / u_band;
        sharp_weight = clamp((t - 0.55) / 0.45, 0.0, 1.0);
        if (t >= 0.0 && t < 1.0) {
            blur_weight = t <= 0.6 ? mix(0.30, 0.85, t / 0.6)
                                   : mix(0.85, 0.0, (t - 0.6) / 0.4);
            fade_weight = t <= 0.5 ? mix(1.0, 0.85, t / 0.5)
                                   : mix(0.85, 0.0, (t - 0.5) / 0.5);
        }
    }
    // scene_draw source order matters: sharp, blurred, then background tint.
    vec4 sharp = texture(u_scene, v_uv) * sharp_weight;
    vec4 blurred = texture(u_blur, v_uv) * blur_weight;
    float fade_alpha = u_fade.a * fade_weight;
    vec4 result = over(vec4(u_fade.rgb * fade_alpha, fade_alpha), over(blurred, sharp));
    if (u_clip_enabled) {
        vec2 half_size = (u_clip.zw - u_clip.xy) * 0.5;
        float radius = min(u_radius, min(half_size.x, half_size.y));
        vec2 q = abs(point - (u_clip.xy + u_clip.zw) * 0.5) - half_size + radius;
        float distance = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - radius;
        result *= clamp(0.5 - distance * u_pixels_per_point, 0.0, 1.0);
    }
    out_color = result;
}
