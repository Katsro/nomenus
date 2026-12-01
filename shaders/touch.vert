#version 450

layout(location = 0) in vec2 a_corner;   // 单位四边形角点 [-1,1]
layout(location = 1) in vec4 a_circle;   // xy = 中心(像素), z = 半径(像素)

layout(push_constant) uniform PC {
    vec2 screen;                          // 交换链像素尺寸
} pc;

layout(location = 0) out vec2 v_local;

void main() {
    v_local = a_corner;
    vec2 px = a_circle.xy + a_corner * a_circle.z;
    vec2 ndc = vec2(px.x / pc.screen.x * 2.0 - 1.0,
                    1.0 - px.y / pc.screen.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
