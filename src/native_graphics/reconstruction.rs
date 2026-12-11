//! Full-range native AV1 main/auxiliary reconstruction. Integer operations
//! preserve the existing FreeRDP AVC444v2 chroma reconstruction and RGB rules.
pub const FRAGMENT: &str = r#"#version 330 core
uniform sampler2D mainY;
uniform sampler2D mainUV;
uniform sampler2D auxY;
uniform sampler2D auxUV;
uniform int codedWidth;
uniform int nativeRgba;
out vec4 result;
ivec2 uv(ivec2 p) {
    if ((p.x&1)!=0) return ivec2(round(vec2(texelFetch(auxY,ivec2(p.x/2,p.y),0).r,texelFetch(auxY,ivec2(codedWidth/2+p.x/2,p.y),0).r)*255.0));
    if ((p.y&1)!=0) {
        vec2 u=texelFetch(auxUV,ivec2(p.x/4,p.y/2),0).rg;
        vec2 v=texelFetch(auxUV,ivec2(codedWidth/4+p.x/4,p.y/2),0).rg;
        return ivec2(round(vec2(u[(p.x%4)/2],v[(p.x%4)/2])*255.0));
    }
    return ivec2(round(texelFetch(mainUV,p/2,0).rg*255.0));
}
void main() {
    ivec2 p=ivec2(gl_FragCoord.xy);
    int y=int(round(texelFetch(mainY,p,0).r*255.0));
    ivec2 c=uv(p);
    if (((p.x|p.y)&1)==0) {
        ivec2 restored=c*4-uv(p+ivec2(1,0))-uv(p+ivec2(0,1))-uv(p+ivec2(1,1));
        restored=clamp(restored,ivec2(0),ivec2(255));
        if(abs(restored.x-c.x)>=30) c.x=restored.x;
        if(abs(restored.y-c.y)>=30) c.y=restored.y;
    }
    c-=128;
    ivec3 bgr=ivec3(y+((475*c.x)>>8),(256*y-48*c.x-120*c.y)>>8,y+((403*c.y)>>8));
    vec3 color=vec3(clamp(bgr,ivec3(0),ivec3(255)))/255.0;
    result=vec4(nativeRgba!=0?color.bgr:color,1.0);
}
"#;
