# Notes for the follow-up: real AC

What milestones 1-5 have shown, and what they have not. The follow-up starts with the car itself
at the player car's position, in AC on a PC with a GPU.

## Shown, with our own test app on Proton 11's Wine, DXVK 3.2.1 and lavapipe

- The DLL hooks swapchain and context, drops scene draws and keeps the UI, pixel for pixel.
- Vulkan draws into textures that D3D11 allocated (D-012), with CPU waits.
- All KN5 files here load, and the Abarth 500 on Magione looks right by eye.
- Transforms from shared memory (`state.md`) arrive in the same frame.

## Open, in the order in which they matter

1. **Loading.** `acvk-inject` starts a program itself. AC is started by a launcher, so `acs.exe`
   needs another way in, for example a proxy DLL that is not `dwrite.dll`, `d3d11.dll` or
   `dxgi.dll` (D-011). Order and conflicts with CSP's own hooks are unknown.
2. **Telling scene from UI.** The rules (`filter.rs`) were only run on the test app. Record a frame
   first with `ACVK_HOOK_TRACE`, without `ACVK_HOOK_SHOW`, with and without CSP. Then set
   `ACVK_HOOK_FILTER`, and add the trace to `crates/hook/traces/`. MSAA resolves, deferred
   contexts, mirrors and in-car screens may need new rules.
3. **Transforms.** A CSP Lua script has to fill the memory of `state.md` with
   `ac.writeMemoryMappedFile`. Check in the installed SDK that this script type has I/O access,
   which fields hold wheel transforms, if angles are in degrees, and if the script runs before
   the frame's first draw. If not, the image is one frame late against the UI.
4. **Real drivers.** Image parameters of shared textures must match exactly (D-012). lavapipe
   ignores mistakes there. Pixel comparisons as in `crates/e2e` find them.
5. **Sync.** Now the app's thread waits for our whole frame. `CpuSync` in `slots.rs` is the one
   place to replace with a shared fence or keyed mutex (T-040).
6. **Loading time.** `Scene::new` reads the models inside the app's frame: about 2 seconds here.
   Move this to a thread, and keep AC's scene until it is done.
7. **Which car and track.** They come from `ACVK_CAR`, `ACVK_SKIN` and `ACVK_TRACK`. AC knows them.
   There is one car: other cars, driver and crew animations and LODs B to D are not handled.
8. **Backbuffer.** Only 8-bit formats with one sample. HDR or a CSP post-processing chain would
   need colour handling, see D-015.
9. **Performance** was never measured on a GPU. There is no batching or multithreading, and the
   shadow map draws all casters of its box.

`materials.md` lists what the pictures lack against AC.
