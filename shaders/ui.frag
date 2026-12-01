#version 450

const float PI = 3.14159265;

layout(location = 0) in vec2 v_local;
layout(location = 1) flat in float v_kind;
layout(location = 2) flat in vec2 v_dir;
layout(location = 3) flat in float v_mag;
layout(location = 4) flat in float v_stroke;
layout(location = 5) flat in float v_radius;
layout(location = 6) flat in vec4 v_color;
layout(location = 0) out vec4 o_color;

void main() {
    vec2  p = v_local * v_radius;              // 相对中心的像素坐标
    float d = length(p);
    float aa = max(fwidth(d), 1.0) * 0.5;

    // 0 = 实心圆
    if (v_kind < 0.5) {
        float a = (1.0 - smoothstep(v_radius - aa, v_radius + aa, d)) * v_color.a;
        if (a <= 0.0) discard;
        o_color = vec4(v_color.rgb, a);
        return;
    }

    // 1 = 摇杆弧（白色，透明度随幅度）
    if (v_kind < 1.5) {
        float R = v_radius - v_stroke * 0.5;
        float w = v_stroke * 0.5;
        float phi = atan(p.y, p.x);
        float dirang = atan(v_dir.y, v_dir.x);
        float h = radians(40.0) * clamp(v_mag, 0.0, 1.0);
        float delta = mod(phi - dirang + PI, 2.0 * PI) - PI;

        float sdf;
        if (abs(delta) >= h) {
            sdf = abs(d - R) - w;
        } else {
            vec2 e1 = R * vec2(cos(dirang - h), sin(dirang - h));
            vec2 e2 = R * vec2(cos(dirang + h), sin(dirang + h));
            sdf = min(length(p - e1), length(p - e2)) - w;
        }

        float a = (1.0 - smoothstep(-aa, aa, sdf)) * clamp(v_mag, 0.0, 1.0) * 0.502;
        if (a <= 0.0) discard;
        o_color = vec4(1.0, 1.0, 1.0, a);
        return;
    }

    // 2 = 摇杆头
    if (v_kind < 2.5) {
        float a = (1.0 - smoothstep(v_radius - aa, v_radius + aa, d))
                * clamp(v_mag, 0.0, 1.0) * 0.502;
        if (a <= 0.0) discard;
        o_color = vec4(1.0, 1.0, 1.0, a);
        return;
    }

    // 3 = 实心矩形（文字像素），v_stroke 里放 halfH
    vec2 dd = abs(p) - vec2(v_radius, v_stroke);
    float sdf = max(dd.x, dd.y);
    float a = (1.0 - smoothstep(-aa, aa, sdf)) * v_color.a;
    if (a <= 0.0) discard;
    o_color = vec4(v_color.rgb, a);
}
