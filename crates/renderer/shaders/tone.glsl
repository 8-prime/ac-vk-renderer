// From linear light to the colours of the picture.

// What a photographer would do to a picture that is right but dull: what is in the sun gets brighter and what is in the
// shade only a little, both with stronger colours. Without this, sunlit things look grey next to those of other games.
vec3 graded(vec3 x) {
    const float SHADE = 1.2;
    const float SUN = 1.42;
    const float COLOR = 1.18;
    float light = max(dot(x, vec3(0.2126, 0.7152, 0.0722)), 1e-5);
    // Bright light is almost white anyway, and would turn yellow. What has a strong colour already would turn to neon.
    float strong = 1.0 - min(min(x.r, x.g), x.b) / max(max(max(x.r, x.g), x.b), 1e-5);
    float color = mix(COLOR, 1.0, max(smoothstep(0.4, 1.5, light), smoothstep(0.55, 0.9, strong)));
    // From a light of 0.05 to one of 0.4.
    float part = smoothstep(-4.322, -1.322, log2(light));
    return max(mix(vec3(light), x, color), vec3(0.0)) * mix(SHADE, SUN, part);
}

// The curve of H. Uchimura, "HDR Theory and Practice" (2017), made for Gran Turismo Sport: a soft
// start in the shadows, middle tones as they are, and highlights that come close to white slowly.
vec3 tone_map(vec3 x) {
    x = graded(x);
    const float WHITE = 1.0;
    const float CONTRAST = 1.0;
    // Where the straight part starts, and how long it is.
    const float START = 0.22;
    const float LENGTH = 0.4;
    const float BLACK = 1.25;
    const float L = (WHITE - START) * LENGTH / CONTRAST;
    const float END = START + CONTRAST * L;
    const float SPEED = CONTRAST * WHITE / (WHITE - END);
    vec3 toe = START * pow(x / START, vec3(BLACK));
    vec3 line = START + CONTRAST * (x - START);
    vec3 shoulder = WHITE - (WHITE - END) * exp(-SPEED * (x - START - L) / WHITE);
    vec3 above_toe = smoothstep(0.0, START, x);
    vec3 in_shoulder = step(START + L, x);
    return mix(toe, mix(line, shoulder, in_shoulder), above_toe);
}

vec3 to_srgb(vec3 light) {
    return mix(1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055, light * 12.92,
        lessThanEqual(light, vec3(0.0031308)));
}

vec4 for_screen(vec3 light, vec2 pixel) {
    vec3 color = to_srgb(clamp(light, 0.0, 1.0));
    // A pattern of less than one step hides the bands of slow gradients, as in the sky.
    float noise = fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715))));
    return vec4(color + (noise - 0.5) / 255.0, 1.0);
}
