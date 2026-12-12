in vec2 v_position;
out vec4 out_color;
uniform sampler2D u_source;
uniform vec2 u_texture_size;
uniform vec2 u_origin;
uniform vec2 u_scale;
uniform vec2 u_clip_size;
uniform bool u_clip_enabled;
uniform float u_radius;
uniform float u_opacity;

void main() {
    vec2 p = v_position - u_origin;
    float coverage = 1.0;
    if (u_clip_enabled) {
        vec2 half_size = u_clip_size * 0.5;
        float radius = min(u_radius, min(half_size.x, half_size.y));
        vec2 q = abs(p - half_size) - (half_size - vec2(radius));
        float distance_to_clip = length(max(q, vec2(0.0)))
                                + min(max(q.x, q.y), 0.0) - radius;
        coverage = clamp(0.5 - distance_to_clip, 0.0, 1.0);
    }

    // A DComposition surface has finite extent even if a caller's clip is
    // larger. Do not smear the final texel across that missing surface area.
    vec2 image_size = u_texture_size * u_scale;
    float image_edge = min(min(p.x, p.y), min(image_size.x - p.x, image_size.y - p.y));
    coverage = min(coverage, clamp(image_edge + 0.5, 0.0, 1.0));
    if (coverage <= 0.0) { discard; }

    // Upload is top-left premultiplied RGBA; normal frames use scale=(1,1).
    // Opacity applies once to the one complete screenshot, including its alpha.
    vec2 uv = (p / u_scale) / u_texture_size;
    out_color = texture(u_source, uv) * (coverage * u_opacity);
}
