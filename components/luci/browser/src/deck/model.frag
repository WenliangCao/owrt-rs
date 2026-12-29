#version 300 es
// The AX3000T as a signed distance field, marched per pixel. It is our own
// drawing: no mesh, texture or photograph is shipped. Units are centimetres,
// taken from the published size and product photographs.
precision highp float;
uniform vec2 res; uniform vec2 rot; uniform vec4 link; uniform float quality; uniform float dark; uniform float dist0; uniform float flow; uniform float pick;
uniform sampler2D print;
out vec4 color;
// Centimetres. +z is the rear panel, y=0 the desk. Dimensions from product photos.
const vec4 ANT = vec4(-9.75,-3.4,3.0,9.4);
float box(vec3 p, vec3 b, float r){ vec3 q=abs(p)-b+r; return length(max(q,0.))+min(max(q.x,max(q.y,q.z)),0.)-r; }
float box2(vec2 p, vec2 b, float r){ vec2 q=abs(p)-b+r; return length(max(q,0.))+min(max(q.x,q.y),0.)-r; }
float cyl(vec3 p, float r, float h){ vec2 d=vec2(length(p.xy)-r,abs(p.z)-h); return min(max(d.x,d.y),0.)+length(max(d,0.)); }
float smin(float a,float b,float k){ float h=max(k-abs(a-b),0.)/k; return min(a,b)-h*h*k*.25; }
vec2 U(vec2 a, vec2 b){ return a.x<b.x?a:b; }
// Leaves the socket along +z, bends down and hangs. x fans out with the drop.
float cable(vec3 p, float r, float fan, float reach){
  p.x-=fan*smoothstep(0.,1.,clamp(-p.y/5.,0.,1.));
  float R=2.2; float d=length(vec2(length(p.xy),p.z-clamp(p.z,0.,reach)));
  vec3 q=p-vec3(0.,-R,reach); 
  float a=atan(q.y,q.z);
  if(q.y>0.&&q.z>0.) d=min(d,length(vec2(length(q.yz)-R,q.x)));
  d=min(d,length(vec2(q.x,length(vec2(q.z-R,q.y-clamp(q.y,-6.,0.))))));
  return d-r;
}
float body(vec3 p){
  float spine=box(p-vec3(0,1.95,0),vec3(11.25,1.95,1.05),.28);
  // Hollow under the tray and the slab-shaped lid sloping to the front.
  vec3 q=p-vec3(0,2.42,-7.55); float c=.9921,s=-.1253; q.yz=mat2(c,s,-s,c)*q.yz;
  float lid=box(q,vec3(11.25,.46,7.05),.34);
  vec3 t=p-vec3(0,1.35,-6.6); float w=t.y*.55;
  float tray=box(t,vec3(10.1+w,1.3,5.9+w*.6),.25); tray=max(tray*.85,q.y+.2);
  float d=min(spine,min(lid,tray));
  return d;
}
float portX(float x){ return clamp(floor((x+.07)/1.33+2.),0.,3.); }
vec2 map(vec3 p){
  vec2 r=vec2(1e3,0.);
  if(p.y<4.6){
    float b=body(p);
    // One recess for four jacks, the DC bowl, MESH button bowl and reset pinhole.
    if(p.z>-1.){
      float hole=box(p-vec3(-.07,1.55,1.),vec3(2.72,.62,1.35),.07);
      b=max(b,-hole);
      b=max(b,-(cyl(p-vec3(-4.1,1.55,1.05),.42,.12)-.03));
      b=max(b,-cyl(p-vec3(-4.1,1.55,.9),.25,.8));
      b=max(b,-(cyl(p-vec3(4.,1.55,1.05),.40,.10)-.03));
      b=max(b,-cyl(p-vec3(-6.5,1.55,1.05),.075,.4));
      r=U(r,vec2(cyl(p-vec3(4.,1.55,1.0),.27,.04)-.03,1.));
      r=U(r,vec2(cyl(p-vec3(-4.1,1.55,.7),.075,.33)-.02,4.));
      float i=portX(p.x); vec3 q=p-vec3(-2.065+i*1.33,1.55,0.);
      r=U(r,vec2(box(q-vec3(0,0,-.2),vec3(.7,.62,.12),.0),2.));
      r=U(r,vec2(box(vec3(abs(q.x)-.665,q.y,q.z-.35),vec3(.045,.62,.62),.01),2.));
      r=U(r,vec2(box(q-vec3(0,-.5,.35),vec3(.66,.13,.62),.01),2.));
      vec3 g=q-vec3(0,.36,.45); float px=clamp(floor(g.x/.1),-4.,3.); g.x-=(px+.5)*.1;
      g.y+=g.z*.35; r=U(r,vec2(box(g,vec3(.022,.02,.42),.01),3.));
    }
    r=U(r,vec2(b,1.));
  } else r.x=p.y-4.2;
  // Four identical folding antennas; the nearest one is enough.
  float ax=p.x< -6.6?ANT.x:p.x<-.2?ANT.y:p.x<6.2?ANT.z:ANT.w;
  vec3 a=p-vec3(ax,0,0);
  float blade=box(a-vec3(0,13.1,1.2),vec3(1.0,8.05,.56-.012*(a.y-13.)),.17);
  blade=max(blade,(a.y-21.05)*.94+(a.z-1.2)*-.34);
  float hinge=box(a-vec3(0,3.78,1.36),vec3(1.12,1.18,.86),.2);
  hinge=max(hinge,-box(vec3(abs(a.x)-.52,a.y-2.6,a.z-1.65),vec3(.3,.3,.36),.05));
  float knuckle=box(a-vec3(0,4.55,.72),vec3(.92,.42,.62),.2);
  r=U(r,vec2(min(blade,min(hinge,knuckle)),1.));
  // Links: a plug and its cable are drawn only while the carrier is up.
  if(p.y<2.6&&p.z>.3){
    float i=portX(p.x); 
    for(float j=-1.;j<2.;j++){
      float k=i+j; if(k<0.||k>3.) continue;
      float on=k<.5?link.x:k<1.5?link.y:k<2.5?link.z:link.w; if(on<.5) continue;
      vec3 q=p-vec3(-2.065+k*1.33,1.5,1.2);
      if(j==0.){
        r=U(r,vec2(box(q-vec3(0,0,.15),vec3(.53,.43,.72),.05),5.));
        r=U(r,vec2(box(q-vec3(0,.5,.35),vec3(.16,.05,.5),.03),5.));
        r=U(r,vec2(box(q-vec3(0,-.02,1.2),vec3(.36-.1*(q.z-1.2),.3-.08*(q.z-1.2),.5),.12),6.));
      }
      r=U(r,vec2(cable(q-vec3(0,0,1.5),.2,(k-1.5)*.55,.5),6.+.01*(k+1.)));
    }
    vec3 q=p-vec3(-4.1,1.55,1.);
    r=U(r,vec2(cyl(q-vec3(0,0,.55),.36,.55)-.05,7.));
    r=U(r,vec2(cyl(q-vec3(0,0,1.3),.25,.3)-.04,7.));
    r=U(r,vec2(cable(q-vec3(0,0,1.5),.15,-1.5,.4),7.));
  } else r.x=min(r.x,max(p.y-2.3,.9-p.z));
  return r;
}
vec3 normal(vec3 p,float e){ vec2 k=vec2(1,-1); return normalize(k.xyy*map(p+k.xyy*e).x+k.yyx*map(p+k.yyx*e).x+k.yxy*map(p+k.yxy*e).x+k.xxx*map(p+k.xxx*e).x); }
float shadow(vec3 o, vec3 d){ float t=.12,s=1.; for(int i=0;i<22;i++){ float h=map(o+d*t).x; s=min(s,9.*h/t); t+=clamp(h,.12,1.6); if(s<.01||t>22.) break; } s=clamp(s,0.,1.); return s*s*(3.-2.*s); }
float occlusion(vec3 p, vec3 n){ float a=0.,w=1.; for(int i=1;i<6;i++){ float h=.16*float(i)*float(i)*.6+.03; a+=(h-map(p+n*h).x)*w; w*=.62; } return clamp(1.-.75*a,0.,1.); }
float ggx(float nh,float a){ float a2=a*a; float d=nh*nh*(a2-1.)+1.; return a2/(3.1416*d*d); }
vec3 sky(vec3 d){ // soft boxes instead of an environment map
  float up=d.y*.5+.5; vec3 c=mix(vec3(.30,.32,.36),vec3(.92,.95,1.),smoothstep(.1,1.,up));
  c+=vec3(1.5)*smoothstep(.72,.95,dot(d,normalize(vec3(-.5,.75,.55))));
  c+=vec3(.55,.65,.85)*smoothstep(.8,.97,dot(d,normalize(vec3(.95,.25,.1))));
  return c; }
vec4 shade(vec3 ro, vec3 rd){
  // Clip to the bounds of the model before marching.
  vec3 lo=vec3(-12.,-7.2,-15.), hi=vec3(12.,21.8,6.2); vec3 a=(lo-ro)/rd,b=(hi-ro)/rd; vec3 mn=min(a,b),mx=max(a,b);
  float t=max(max(mn.x,mn.y),mn.z), far=min(min(mx.x,mx.y),mx.z); if(far<t) return vec4(0);
  vec2 h=vec2(1.,0.); bool hit=false; float px=1.4/(res.y)*.36;
  for(int i=0;i<110;i++){ h=map(ro+rd*t); if(h.x<px*t*.6){hit=true;break;} t+=h.x*.9; if(t>far) break; }
  if(!hit) return vec4(0);
  vec3 p=ro+rd*t; float m=h.y; vec3 n=normal(p,max(.004,px*t*.7)); 
  vec3 alb=vec3(.835,.84,.85); float rough=.5,f0=.04,metal=0.; vec3 glow=vec3(0);
  if(m<1.5){
    if(n.y>.8&&p.z<-1.3&&p.y<4.){ // perforated lid
      vec2 g=vec2(p.x,p.z+1.6)*2.35; vec2 c=fract(g)-.5; float foot=px*t*2.35*1.2;
      float dotm=1.-smoothstep(.17-foot,.17+foot,length(c));
      float in1=step(abs(p.x),10.4)*step(-13.9,p.z)*step(p.z,-1.7);
      float open=step(p.z,-3.)*step(-9.4+3.2*step(1.2,p.x)*step(p.x,6.4),p.z)*step(abs(p.x),9.3);
      alb=mix(alb,mix(vec3(.62,.63,.65),vec3(.10,.105,.115),step(.5,open)),dotm*in1*mix(.75,1.,open));
    }
    if(abs(n.z)>.8&&p.z<-14.2&&abs(p.x)<.75&&abs(p.y-1.62)<.1){ alb=vec3(.25,.5,1.); glow=vec3(.10,.32,1.)*1.5; }
    if(n.z>.9&&p.z>1.&&p.z<1.1&&p.y<3.9){ // debossed print on the rear panel
      vec2 uv=vec2((p.x+8.)/16.,(p.y)/3.9); vec4 tx=texture(print,uv); alb=mix(alb,tx.rgb,tx.a); }
    float seam=smoothstep(.035,.0,abs(p.y-4.98))*step(p.z,2.3); alb*=1.-.45*seam*step(4.6,p.y);
  } else if(m<2.5){ alb=vec3(.035,.037,.042); rough=.45; if(abs(portX(p.x)-pick)<.5) glow=vec3(.05,.22,.75); }
  else if(m<3.5){ alb=vec3(.95,.72,.32); metal=1.; rough=.3; }
  else if(m<4.5){ alb=vec3(.8); metal=1.; rough=.25; }
  else if(m<5.5){ alb=vec3(.62,.72,.80); rough=.12; f0=.09; float w=fract(p.x*7.5+.5); alb=mix(alb,vec3(.95,.74,.35),step(.6,w)*step(1.62,p.y)*.6);}
  else if(m<6.5){ alb=vec3(.36,.52,.74); rough=.38; float k=floor((m-6.)*100.+.5)-1.; float s=(k<-.5)?0.:1.;
     float wave=pow(.5+.5*sin(p.y*1.5-p.z*1.5+flow*6.2832+k*1.7),6.); glow=vec3(.05,.30,1.)*(.16+1.5*wave)*s; }
  else { alb=vec3(.80,.805,.815); rough=.45; }
  vec3 L=normalize(vec3(-.45,.85,.62)); float nl=max(dot(n,L),0.); float sh=nl>0.?shadow(p+n*.03,L):0.;
  float ao=occlusion(p,n); vec3 H=normalize(L-rd); vec3 R=reflect(rd,n);
  float fres=f0+(1.-f0)*pow(1.-max(dot(n,-rd),0.),5.);
  vec3 amb=mix(vec3(.24,.25,.28),vec3(.62,.66,.74),n.y*.5+.5)+vec3(.16,.18,.23)*max(n.z,0.);
  vec3 diff=alb*(1.-metal);
  vec3 c=diff*(amb*ao*mix(.92,.70,dark)+vec3(1.12,1.08,1.02)*nl*sh*mix(.92,.80,dark));
  c+=diff*vec3(.35,.42,.6)*max(dot(n,normalize(vec3(.9,.15,.4))),0.)*.22*ao;
  vec3 spec=mix(vec3(fres),alb,metal);
  c+=spec*sky(R)*ao*mix(.65,.25,rough); c+=spec*ggx(max(dot(n,H),0.),rough*rough)*nl*sh*.8;
  c+=glow;
  c=c*1.02; c=(c*(2.51*c+.03))/(c*(2.43*c+.59)+.14); c=pow(c,vec3(1./2.2));
  float fade=smoothstep(-6.8,-2.4,p.y); return vec4(c,1.)*fade;
}
void main(){
  float cy=cos(rot.x),sy=sin(rot.x),cp=cos(rot.y),sp=sin(rot.y);
  vec3 dir=vec3(sy*cp,sp,cy*cp); vec3 at=vec3(0.,7.9,-3.5);
  vec3 ro=at+dir*dist0; vec3 f=-dir; vec3 rt=normalize(vec3(cy,0,-sy)); vec3 up=cross(rt,f);
  vec4 sum=vec4(0); int n=quality>1.5?3:quality>.5?2:1;
  for(int y=0;y<3;y++) for(int x=0;x<3;x++){ if(x>=n||y>=n) continue;
    vec2 o=(vec2(x,y)+.5)/float(n)-.5; vec2 uv=(gl_FragCoord.xy+o-.5*res)/res.y;
    vec3 rd=normalize(f*2.78+rt*uv.x+up*uv.y); sum+=shade(ro,rd); }
  color=sum/float(n*n);
}
