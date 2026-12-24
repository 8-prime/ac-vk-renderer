// Scene -----------------------------------------------------------------------------------

cbuffer Object : register(b0)
{
    float4x4 model_view_projection;
    float4 object_color;
    float4 instance_step;
};

struct SceneVarying
{
    float4 position : SV_Position;
    float3 normal : NORMAL;
};

SceneVarying scene_vs(float3 position : POSITION, float3 normal : NORMAL,
                      uint instance : SV_InstanceID)
{
    SceneVarying output;
    float3 moved = position + instance_step.xyz * (float)instance;
    output.position = mul(model_view_projection, float4(moved, 1.0));
    output.normal = normal;
    return output;
}

// Displayed brightness is 0.8 on x faces, 1.0 on y faces and 0.6 on z faces.
float4 scene_ps(SceneVarying input) : SV_Target
{
    float light = dot(abs(input.normal), float3(0.64, 1.0, 0.36));
    return float4(object_color.rgb * light, 1.0);
}

// Post-processing -------------------------------------------------------------------------

Texture2D source : register(t0);

float4 post_vs(uint vertex : SV_VertexID) : SV_Position
{
    float2 corner = float2((float)((vertex << 1) & 2), (float)(vertex & 2));
    return float4(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
}

float4 post_ps(float4 position : SV_Position) : SV_Target
{
    float3 color = source.Load(int3((int2)position.xy, 0)).rgb;
    return float4(sqrt(saturate(color)), 1.0);
}

// UI --------------------------------------------------------------------------------------

cbuffer Screen : register(b0)
{
    float4 screen_size;
};

SamplerState point_sampler : register(s0);

struct UiVarying
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD;
    float4 color : COLOR;
};

UiVarying ui_vs(float2 position : POSITION, float2 uv : TEXCOORD, float4 color : COLOR)
{
    UiVarying output;
    float2 unit = position / screen_size.xy;
    output.position = float4(unit.x * 2.0 - 1.0, 1.0 - unit.y * 2.0, 0.0, 1.0);
    output.uv = uv;
    output.color = color;
    return output;
}

float4 ui_ps(UiVarying input) : SV_Target
{
    return input.color * source.Sample(point_sampler, input.uv);
}
