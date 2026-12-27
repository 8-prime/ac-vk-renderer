-- Writes the shared memory that docs/state.md describes, once per frame.

local VERSION = 2
local HEADLIGHTS, BRAKE_LIGHTS, TRACK_LIGHTS = 1, 2, 4

-- Plain 4-byte numbers only: vec3 or mat4x4 could bring padding.
local memory = ac.writeMemoryMappedFile('acvk-state', [[
  uint32_t version;
  uint32_t sequence;
  uint32_t frame;
  float time;
  float eye[3];
  float forward[3];
  float up[3];
  float fov;
  float body[16];
  float wheels[64];
  float rolled[4];
  float sun[3];
  float wetness;
  uint32_t lights;
]])

local rolled = { 0, 0, 0, 0 }
local time = 0
local logged = false

local function setVector(target, value)
  target[0], target[1], target[2] = value.x, value.y, value.z
end

local function setMatrix(target, offset, value)
  for i, row in ipairs({ value.row1, value.row2, value.row3, value.row4 }) do
    local at = offset + (i - 1) * 4
    target[at], target[at + 1], target[at + 2], target[at + 3] = row.x, row.y, row.z, row.w
  end
end

local function describe(name, m)
  ac.log(string.format('%s: x %s, y %s, z %s, at %s', name, m.row1, m.row2, m.row3, m.row4))
end

function script.update(dt)
  local sim = ac.getSim()
  local car = ac.getCar(math.max(sim.focusedCar, 0))
  if not car then return end

  if not logged then
    logged = true
    describe('body', car.bodyTransform)
    for i = 0, 3 do describe('wheel ' .. i, car.wheels[i].transform) end
    ac.log('camera', sim.cameraPosition, sim.cameraLook, sim.cameraUp, sim.cameraFOV)
    ac.log('light', sim.lightDirection, 'sun angle', ac.getSunAngle())
  end

  -- `sim.dt` is 0 while the game is paused.
  time = time + sim.dt
  -- An odd sequence tells the reader that a write is going on.
  memory.sequence = bit.bor(memory.sequence + 1, 1)
  memory.version = VERSION
  memory.frame = sim.frame
  memory.time = time
  setVector(memory.eye, sim.cameraPosition)
  setVector(memory.forward, sim.cameraLook)
  setVector(memory.up, sim.cameraUp)
  memory.fov = math.rad(sim.cameraFOV)
  setMatrix(memory.body, 0, car.bodyTransform)
  for i = 0, 3 do
    local wheel = car.wheels[i]
    setMatrix(memory.wheels, i * 16, wheel.transform)
    rolled[i + 1] = (rolled[i + 1] + wheel.angularSpeed * sim.dt) % (2 * math.pi)
    memory.rolled[i] = rolled[i + 1]
  end
  -- CSP has the direction in which the light goes. Ours is towards the sun.
  setVector(memory.sun, -sim.lightDirection)
  memory.wetness = math.saturateN(sim.rainWetness)
  memory.lights = (car.headlightsActive and HEADLIGHTS or 0)
    + (car.brakeLightsActive and BRAKE_LIGHTS or 0)
  memory.sequence = memory.sequence + 1
end
