#version 450

const float PI = 3.14159265;

layout(location = 0) in vec2 v_local;
layout(location = 1) flat in float v_kind;
layout(location = 2) flat in vec2 v_dir;
layout(location = 3) flat in float v_mag;
layout(location = 4) flat in float v_stroke;
layout(location = 5) flat in float v_radius;
layout(location = 0) out vec4 o_color;

void main() {
    float d = length(v_local) * v_radius;      // 像素距离
    float aa = max(fwidth(d), 1.0) * 0.5;      // 1px 抗锯齿，不做柔化

    // 0 = 触点圆（黄，不透明）
    if (v_kind < 0.5) {
        float a = 1.0 - smoothstep(v_radius - aa, v_radius + aa, d);
        if (a <= 0.0) discard;
        o_color = vec4(1.0, 0.78, 0.25, a);
        return;
    }

    // 摇杆：白色，alpha = 幅度 × 128/255（等价 Lua 的 setAlpha(a1*128)）
    float alpha = clamp(v_mag, 0.0, 1.0) * 0.502;

    // 1 = 弧
    if (v_kind < 1.5) {
        float mid   = v_radius - v_stroke * 0.5;
        float halfw = v_stroke * 0.5;
        float r     = abs(d - mid) - halfw;    // <0 在环带内
        float a     = (1.0 - smoothstep(-aa, aa, r)) * alpha;
        if (a <= 0.0) discard;

        float ang    = atan(v_local.y, v_local.x);
        float dirang = atan(v_dir.y, v_dir.x);
        float diff   = abs(mod(ang - dirang + PI, 2.0 * PI) - PI);
        if (diff < radians(40.0) * clamp(v_mag, 0.0, 1.0)) discard;

        o_color = vec4(1.0, 1.0, 1.0, a);
        return;
    }

    // 2 = 摇杆头（实心白点）
    float a = (1.0 - smoothstep(v_radius - aa, v_radius + aa, d)) * alpha;
    if (a <= 0.0) discard;
    o_color = vec4(1.0, 1.0, 1.0, a);
}
