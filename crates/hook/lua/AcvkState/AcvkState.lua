-- Writes the shared memory that docs/state.md describes, once per frame.

local VERSION = 3
local MAX_CARS = 128
local PRESENT, HEADLIGHTS, BRAKE_LIGHTS = 1, 2, 4
local NO_CAR = 0xffffffff
local TRACK_LAMPS = 1
-- The lamps of the track are on while the sun is lower than this, as in `daylight.rs`.
local DUSK = 0.06
-- Skins can change during a session. Looking for that in each frame would be a waste.
local FRAMES_BETWEEN_NAMES = 30

-- Plain 4-byte numbers and names only: vec3 or mat4x4 could bring padding.
local memory = ac.writeMemoryMappedFile('acvk-state', [[
  uint32_t version;
  uint32_t sequence;
  uint32_t frame;
  float time;
  float eye[3];
  float forward[3];
  float up[3];
  float fov;
  uint32_t focused;
  uint32_t count;
  float sun[3];
  float wetness;
  uint32_t lights;
  struct {
    uint32_t flags;
    float body[16];
    float wheels[64];
    float rolled[4];
    char id[128];
    char skin[128];
  } cars[128];
]])

-- For each car: the angles of its wheels and its names.
local known = {}
local frames = 0
local time = 0
local logged = false

local function setVector(target, value)
  target[0], target[1], target[2] = value.x, value.y, value.z
end

local function setRow(target, at, row)
  target[at], target[at + 1], target[at + 2], target[at + 3] = row.x, row.y, row.z, row.w
end

local function setMatrix(target, at, value)
  setRow(target, at, value.row1)
  setRow(target, at + 4, value.row2)
  setRow(target, at + 8, value.row3)
  setRow(target, at + 12, value.row4)
end

local function describe(name, m)
  ac.log(string.format('%s: x %s, y %s, z %s, at %s', name, m.row1, m.row2, m.row3, m.row4))
end

local function logOnce(sim)
  logged = true
  ac.log('cars', sim.carsCount, 'focused', sim.focusedCar)
  if sim.carsCount > MAX_CARS then ac.log('only the first are passed on:', MAX_CARS) end
  local car = ac.getCar(0)
  if car then
    describe('body', car.bodyTransform)
    for i = 0, 3 do describe('wheel ' .. i, car.wheels[i].transform) end
  end
  ac.log('camera', sim.cameraPosition, sim.cameraLook, sim.cameraUp, sim.cameraFOV)
  ac.log('light', sim.lightDirection, 'sun angle', ac.getSunAngle())
end

-- Towards the sun. The light of CSP stops just above the horizon, or is that of the moon.
local function towardsSun(sim)
  local light = -sim.lightDirection
  local height = math.cos(math.rad(ac.getSunAngle()))
  if height > light.y - 0.01 then return light end
  -- Our moon is where the sun is not.
  if height < 0 and light.y > 0.1 then return -light end
  local flat = math.sqrt(light.x * light.x + light.z * light.z)
  local width = math.sqrt(1 - height * height) / math.max(flat, 1e-3)
  return vec3(light.x * width, height, light.z * width)
end

local function writeCar(target, index, car, dt)
  local own = known[index]
  if not own then
    own = { rolled = { 0, 0, 0, 0 } }
    known[index] = own
  end
  if not own.id or frames % FRAMES_BETWEEN_NAMES == 0 then
    local id, skin = ac.getCarID(index) or '', ac.getCarSkinID(index) or ''
    if id ~= own.id or skin ~= own.skin then
      own.id, own.skin = id, skin
      -- Too long ones would have no zero at their end.
      target.id = #id < 128 and id or ''
      target.skin = #skin < 128 and skin or ''
      ac.log('car', index, id, skin)
    end
  end
  setMatrix(target.body, 0, car.bodyTransform)
  for i = 0, 3 do
    local wheel = car.wheels[i]
    setMatrix(target.wheels, i * 16, wheel.transform)
    local angle = (own.rolled[i + 1] + wheel.angularSpeed * dt) % (2 * math.pi)
    -- Once it is not a number, it would stay so.
    if angle ~= angle then angle = 0 end
    own.rolled[i + 1] = angle
    target.rolled[i] = angle
  end
  target.flags = PRESENT
    + (car.headlightsActive and HEADLIGHTS or 0)
    + (car.brakeLightsActive and BRAKE_LIGHTS or 0)
end

function script.update(dt)
  local sim = ac.getSim()
  if not logged then logOnce(sim) end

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
  memory.focused = sim.focusedCar >= 0 and sim.focusedCar or NO_CAR
  local sun = towardsSun(sim)
  setVector(memory.sun, sun)
  memory.wetness = math.saturateN(sim.rainWetness)
  memory.lights = sun.y < DUSK and TRACK_LAMPS or 0
  local count = math.min(sim.carsCount, MAX_CARS)
  memory.count = count
  for i = 0, count - 1 do
    local car = ac.getCar(i)
    if car and car.isActive and car.isConnected then
      writeCar(memory.cars[i], i, car, sim.dt)
    else
      memory.cars[i].flags = 0
    end
  end
  memory.sequence = memory.sequence + 1
  frames = frames + 1
end
