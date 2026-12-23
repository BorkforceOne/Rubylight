/** The film: one way from light to screen colours for everything drawn on the stage. */

/** GLSL: `film(light)` gives the finished colour, `print(colour)` darkens the side where the page's text stands (or, below
 *  zero, lightens it for dark text) and adds a fine even grain that also hides steps in the night sky. */
export const film = `
uniform vec4 veil;
vec3 film(vec3 v){
  const mat3 m=mat3(.842479062253094,.0423282422610123,.0423756549057051,.0784335999999992,.878468636469772,.0784336,.0792237451477643,.0791661274605434,.879142973793104);
  const mat3 n=mat3(1.19687900512017,-.0528968517574562,-.0529716355144438,-.0980208811401368,1.15190312990417,-.0980434501171241,-.0990297440797205,-.0989611768448433,1.15107367264116);
  v=m*v;
  v=clamp((log2(max(v,vec3(1e-10)))+12.47393)/16.500004,0.,1.);
  vec3 a=v*v,b=a*a;
  v=15.5*b*a-40.14*b*v+31.96*b-6.868*a*v+.4298*a+.1191*v-.00232;
  v=pow(max(v,vec3(0.)),vec3(1.06));
  float l=dot(v,vec3(.2126,.7152,.0722));
  v=mix(vec3(l),v,1.22);
  return clamp(n*v,0.,1.);
}
float noise(vec2 p){ return fract(52.9829189*fract(dot(floor(p),vec2(.06711056,.00583715)))); }
vec4 print(vec3 c){
  float k=veil.z*(1.-smoothstep(veil.x,veil.y,gl_FragCoord.x*veil.w));
  c=k<0.?mix(c,vec3(.965,.955,.945),-k):c*(1.-k);
  return vec4(c+(noise(gl_FragCoord.xy)-.5)/255.,1.);
}
`
