#version 460

// One triangle that covers the whole picture.
void main() {
    vec2 at = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
    gl_Position = vec4(at * 4.0 - 1.0, 0.0, 1.0);
}
