// A single screen-space triangle; original screenshot texels stay at their
// physical size unless the explicit fallback frame supplies a different scale.
uniform vec2 u_screen;
uniform vec4 u_bounds;
out vec2 v_position;
void main() {
    vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    v_position = mix(u_bounds.xy, u_bounds.zw, corner);
    gl_Position = vec4(v_position.x / u_screen.x * 2.0 - 1.0,
                       1.0 - v_position.y / u_screen.y * 2.0, 0.0, 1.0);
}
