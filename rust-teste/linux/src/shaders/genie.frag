in vec2 v_position;
out vec4 out_color;
uniform sampler2D u_source;
uniform vec2 u_texture_size;
// [m11,m21,m41] and [m22,m24,m42,m44], as in genio.rs::mat4.
uniform vec3 u_project_x;
uniform vec4 u_project_y;
uniform vec3 u_edges[4];
uniform float u_opacity;
void main() {
    float distance_to_edge = 1e20;
    for (int edge = 0; edge < 4; ++edge) {
        distance_to_edge = min(distance_to_edge,
                              dot(u_edges[edge], vec3(v_position, 1.0)));
    }
    // DComposition requests SOFT borders. This is a one-physical-pixel
    // analytic polygon edge, not a claim of DWM rasterizer pixel parity.
    float coverage = clamp(distance_to_edge + 0.5, 0.0, 1.0);
    if (coverage <= 0.0) { discard; }
    float divisor = u_project_y.x - v_position.y * u_project_y.y;
    if (abs(divisor) < 1e-10) { discard; }
    float y = (v_position.y * u_project_y.w - u_project_y.z) / divisor;
    float w = u_project_y.y * y + u_project_y.w;
    float x = (v_position.x * w - u_project_x.y * y - u_project_x.z)
              / u_project_x.x;
    // The uploaded source is top-left premultiplied RGBA. Source y=0 maps to
    // texture v=0, independently of the bottom-left destination FBO origin.
    out_color = texture(u_source, vec2(x, y) / u_texture_size)
                * (coverage * u_opacity);
}
