#version 460

layout(push_constant) uniform Constants {
    // Radians. The first corner points up at zero, and turns clockwise.
    float angle;
    float aspect;
};

layout(location = 0) out vec3 color;

void main() {
    const float third = 2.0943951;
    float a = angle + third * gl_VertexIndex;
    gl_Position = vec4(0.6 * vec2(sin(a) / aspect, -cos(a)), 0.0, 1.0);
    color = vec3(gl_VertexIndex == 0, gl_VertexIndex == 1, gl_VertexIndex == 2);
}
