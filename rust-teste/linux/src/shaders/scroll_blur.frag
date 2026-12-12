in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_image;
uniform vec2 u_step;
uniform float u_sigma;
uniform int u_kernel_count;
uniform vec2 u_kernel[129]; // paired offset and normalized weight; radius <= 256
void main() {
    if (u_kernel_count > 0) {
        // LINEAR combines adjacent taps in all four premultiplied channels.
        // Keep full-scene mirrored coordinates, including odd-radius tails.
        vec4 sum = texture(u_image, v_uv) * u_kernel[0].y;
        for (int i = 1; i < u_kernel_count; ++i) {
            vec2 delta = u_step * u_kernel[i].x;
            sum += (texture(u_image, v_uv - delta) + texture(u_image, v_uv + delta)) * u_kernel[i].y;
        }
        out_color = sum;
        return;
    }
    // D2D Gaussian STANDARD_DEVIATION=12 DIP, BORDER_MODE_HARD.
    // HARD preserves output bounds and mirrors out-of-bounds input samples;
    // the scene textures use GL_MIRRORED_REPEAT, not CLAMP_TO_EDGE.
    // The source is premultiplied UI content, not the parent framebuffer.
    int radius = int(ceil(3.0 * u_sigma));
    vec4 sum = vec4(0.0);
    float total = 0.0;
    for (int i = -radius; i <= radius; ++i) {
        float d = float(i);
        float weight = exp(-0.5 * d * d / (u_sigma * u_sigma));
        sum += texture(u_image, v_uv + u_step * d) * weight;
        total += weight;
    }
    out_color = sum / total;
}
