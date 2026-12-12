in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_layer;
uniform float u_opacity;
void main() {
    // The root DirectComposition opacity applies once to the combined levels,
    // regular/row-averaged surfaces and overlapping strips.
    out_color = texture(u_layer, v_uv) * u_opacity;
}
