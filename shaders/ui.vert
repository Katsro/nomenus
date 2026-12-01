#version 450

layout(location = 0) in vec2 a_corner;
layout(location = 1) in vec4 a_shape;    // xy=中心(px) z=半径/半宽 w=类型
layout(location = 2) in vec4 a_extra;    // xy=方向 z=幅度 w=描边宽/halfH
layout(location = 3) in vec4 a_color;    // rgba

layout(push_constant) uniform PC {
    vec2 screen;
} pc;

layout(location = 0) out vec2 v_local;
layout(location = 1) flat out float v_kind;
layout(location = 2) flat out vec2 v_dir;
layout(location = 3) flat out float v_mag;
layout(location = 4) flat out float v_stroke;
layout(location = 5) flat out float v_radius;
layout(location = 6) flat out vec4 v_color;

void main() {
    v_local  = a_corner;
    v_kind   = a_shape.w;
    v_dir    = a_extra.xy;
    v_mag    = a_extra.z;
    v_stroke = a_extra.w;
    v_radius = a_shape.z;
    v_color  = a_color;

    vec2 px = a_shape.xy + a_corner * a_shape.z;
    // Vulkan 的 NDC：y = -1 在屏幕顶部
    vec2 ndc = vec2(px.x / pc.screen.x * 2.0 - 1.0,
                    px.y / pc.screen.y * 2.0 - 1.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
