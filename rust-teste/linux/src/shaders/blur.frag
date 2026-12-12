in vec2 v_uv;
out vec4 out_color;
uniform sampler2D u_image;
uniform vec2 u_step;
uniform float u_sigma;
uniform bool u_flip;
// Captured menus and mirrored native frost use the same discrete Gaussian,
// combining adjacent taps through linear filtering. Static Shell backdrops
// and kernels beyond the complete supported radius retain the path below.
uniform int u_kernel_count;
uniform vec2 u_kernel[129]; // offset, normalized weight; complete radius <= 256
void main() {
    if (u_kernel_count > 0) {
        vec2 center = v_uv;
        if (u_flip) center.y = 1.0 - center.y;
        vec4 sum = texture(u_image, center) * u_kernel[0].y;
        for (int i = 1; i < u_kernel_count; ++i) {
            vec2 delta = u_step * u_kernel[i].x;
            vec2 a = v_uv - delta;
            vec2 b = v_uv + delta;
            if (u_flip) {
                a.y = 1.0 - a.y;
                b.y = 1.0 - b.y;
            }
            sum += (texture(u_image, a) + texture(u_image, b)) * u_kernel[i].y;
        }
        out_color = sum;
        return;
    }
    int radius = int(ceil(3.0 * max(u_sigma, 0.01)));
    vec4 sum = vec4(0.0);
    float total = 0.0;
    for (int i = -radius; i <= radius; ++i) {
        float d = float(i);
        float weight = exp(-0.5 * d * d / max(u_sigma * u_sigma, 0.0001));
        vec2 uv = v_uv + u_step * d;
        if (u_flip) uv.y = 1.0 - uv.y;
        sum += texture(u_image, uv) * weight;
        total += weight;
    }
    out_color = sum / total;
}
