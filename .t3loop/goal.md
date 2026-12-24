# Goal

## Objective
Prove on this server the full chain for replacing Assetto Corsa's 3D rendering in-process:
an injected Windows x64 DLL drops a D3D11 app's scene draws, keeps its UI, and shows our own
Vulkan image of a real KN5 car and track underneath. The app here is our own D3D11 test app,
run under Proton's Wine and DXVK. Design and known limits: see the repository `README.md`.

## Scope
- Milestones 1-5: test app, hook DLL, shared texture, draw filtering, KN5 renderer.
- The renderer draws the real Abarth 500 on Magione, textured and lit: diffuse, normal maps,
  alpha test and blend, sun plus ambient light, one shadow map. AC's shaders are grouped into
  a few of our own.
- The result is shown through the DLL inside the test app, under its fake UI.
- lavapipe as the test driver, with CPU waits between the two devices.

## Non-goals
- Running in real AC (brief milestone 6). That is a follow-up loop, starting with the car itself.
- Reading transforms from CSP.
- Reflections, multimap and detail materials, cascaded shadows, tone mapping, ray tracing.
- Performance targets. lavapipe frame rates say nothing about real hardware.
- GPU sync on real hardware, unless the GPU becomes available (T-040).

## Definition of done
- One documented command runs the test app with the DLL and saves a frame showing the textured,
  lit Abarth 500 on Magione, with the fake UI on top and none of the fake scene visible.
- An automated test proves the UI pixels match the run without the DLL.
- Car and camera move over several frames from transforms supplied by the test app.
- All checks in `working-model.md` pass, and tests skip cleanly without `assets/ac/`.
- Milestones 1-5 are done, and the user has merged the M5 branch into `main`.
- T-040 may still be blocked.
