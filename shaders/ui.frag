#version 450

const float PI = 3.14159265;

layout(location = 0) in vec2 v_local;
layout(location = 1) flat in float v_kind;
layout(location = 2) flat in vec2 v_dir;
layout(location = 3) flat in float v_mag;
layout(location = 0) out vec4 o_color;

void main() {
    float d = length(v_local);

    if (v_kind < 0.5) {
        // 实心圆
        if (d > 1.0) discard;
        float a = 1.0 - smoothstep(0.90, 1.0, d);
        o_color = vec4(1.0, 0.78, 0.25, a);
        return;
    }

    // 摇杆环：一条带缺口的弧，缺口朝向拖动方向
    if (d > 1.0 || d < 0.70) discard;
    float band = smoothstep(0.70, 0.76, d) * (1.0 - smoothstep(0.94, 1.0, d));

    float ang    = atan(v_local.y, v_local.x);
    float dirang = atan(v_dir.y, v_dir.x);
    float diff   = abs(mod(ang - dirang + PI, 2.0 * PI) - PI);

    float halfgap = radians(40.0) * clamp(v_mag, 0.0, 1.0);
    if (diff < halfgap) discard;

    // 幅度越小越淡（对应 Lua 里 p.setAlpha(a1*128)）
    float a = band * clamp(v_mag, 0.0, 1.0) * 0.95;
    o_color = vec4(1.0, 1.0, 1.0, a);
}
