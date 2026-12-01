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
    vec2  p = v_local * v_radius;              // 相对中心的像素坐标
    float d = length(p);
    float aa = max(fwidth(d), 1.0) * 0.5;      // 1px 抗锯齿

    // 0 = 触点圆（黄，不透明）
    if (v_kind < 0.5) {
        float a = 1.0 - smoothstep(v_radius - aa, v_radius + aa, d);
        if (a <= 0.0) discard;
        o_color = vec4(1.0, 0.78, 0.25, a);
        return;
    }

    // 摇杆：白色，alpha = 幅度 × 128/255
    float alpha = clamp(v_mag, 0.0, 1.0) * 0.502;

    // 1 = 弧（Paint.Style.STROKE + Paint.Cap.ROUND）
    if (v_kind < 1.5) {
        float R = v_radius - v_stroke * 0.5;   // 弧中心线半径
        float w = v_stroke * 0.5;              // 半描边
        float phi = atan(p.y, p.x);
        float dirang = atan(v_dir.y, v_dir.x);
        float h = radians(40.0) * clamp(v_mag, 0.0, 1.0);   // 缺口半角

        float delta = mod(phi - dirang + PI, 2.0 * PI) - PI;

        float sdf;
        if (abs(delta) >= h) {
            sdf = abs(d - R) - w;              // 环带
        } else {
            // 缺口里：到两个圆头端点圆的距离 —— 这就是 Cap.ROUND
            vec2 e1 = R * vec2(cos(dirang - h), sin(dirang - h));
            vec2 e2 = R * vec2(cos(dirang + h), sin(dirang + h));
            sdf = min(length(p - e1), length(p - e2)) - w;
        }

        float a = (1.0 - smoothstep(-aa, aa, sdf)) * alpha;
        if (a <= 0.0) discard;
        o_color = vec4(1.0, 1.0, 1.0, a);
        return;
    }

    // 2 = 摇杆头（drawPoint 的圆头）
    float a = (1.0 - smoothstep(v_radius - aa, v_radius + aa, d)) * alpha;
    if (a <= 0.0) discard;
    o_color = vec4(1.0, 1.0, 1.0, a);
}
