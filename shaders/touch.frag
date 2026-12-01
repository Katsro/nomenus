#version 450

layout(location = 0) in vec2 v_local;
layout(location = 0) out vec4 o_color;

void main() {
    float d = length(v_local);
    if (d > 1.0) discard;                 // 裁成圆
    float a = 1.0 - smoothstep(0.90, 1.0, d);   // 边缘一像素级柔化
    o_color = vec4(1.0, 0.78, 0.25, a);
}
