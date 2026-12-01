#version 450

layout(location = 0) in vec2 a_corner;
layout(location = 1) in vec4 a_shape;    // xy=中心(逻辑px) z=半径/半宽 w=类型
layout(location = 2) in vec4 a_extra;    // xy=方向 z=幅度 w=描边宽/halfH
layout(location = 3) in vec4 a_color;    // rgba

// xy = 逻辑屏幕尺寸（合成后看到的那一版）；z = 进缓冲的映射方式
//   0 原样   1 顺时针 90°   2 逆时针 90°   3 转置
layout(push_constant) uniform PC {
    vec2 screen;
    int rot;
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

    // 逻辑像素：内容一律按「合成后看到的横屏」摆
    vec2 px = a_shape.xy + a_corner * a_shape.z;

    // Android 上 surface 可能带 ROTATE_90：缓冲是竖的，合成器再转成横的。
    // 这里把逻辑坐标先转进缓冲朝向，合成后才正。
    vec2 buf = px;
    vec2 bdim = pc.screen;
    if (pc.rot == 1) {
        buf = vec2(pc.screen.y - px.y, px.x);
        bdim = vec2(pc.screen.y, pc.screen.x);
    } else if (pc.rot == 2) {
        buf = vec2(px.y, pc.screen.x - px.x);
        bdim = vec2(pc.screen.y, pc.screen.x);
    } else if (pc.rot == 3) {
        buf = vec2(px.y, px.x);
        bdim = vec2(pc.screen.y, pc.screen.x);
    }

    // Vulkan 的 NDC：y = -1 在缓冲顶部
    vec2 ndc = vec2(buf.x / bdim.x * 2.0 - 1.0,
                    buf.y / bdim.y * 2.0 - 1.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
