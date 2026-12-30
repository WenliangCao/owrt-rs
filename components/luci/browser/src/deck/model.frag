#version 300 es
// AX3000T in centimetres. Y is up, +Z faces the sockets, -Z the indicator.
precision highp float;
uniform vec2 res;
uniform vec2 rot;
uniform vec3 frame;
uniform vec4 link;
uniform float pick;
uniform float lamp;
uniform float dark;
uniform float quality;
uniform sampler2D print;
out vec4 color;

const float WHITE = 1.;
const float COVER = 2.;
const float JACK = 3.;
const float GOLD = 4.;
const float STEEL = 5.;
const float SHAFT = 6.;
const float PANEL = 7.;

float rounded(vec2 p, vec2 halfSize, float radius) {
    vec2 q = abs(p) - halfSize + radius;
    return length(max(q, 0.)) + min(max(q.x, q.y), 0.) - radius;
}

// Keep the moulded outline round and the edge break much finer than the corners.
float extrude(float outline, float face, float bevel) {
    vec2 q = vec2(outline, face) + bevel;
    return length(max(q, 0.)) + min(max(q.x, q.y), 0.) - bevel;
}

float block(vec3 p, vec3 halfSize, float radius) {
    vec3 q = abs(p) - halfSize + radius;
    return length(max(q, 0.)) + min(max(q.x, max(q.y, q.z)), 0.) - radius;
}

vec2 nearer(vec2 a, float distanceToPart, float material) {
    return a.x < distanceToPart ? a : vec2(distanceToPart, material);
}

// The lid rises towards the hinges. All detail, including the lens, uses this
// same local frame, so it cannot drift off the front lip as the slope changes.
vec3 lidSpace(vec3 p) {
    vec3 q = p - vec3(0., 2.58, -7.10);
    return vec3(q.x, .9909*q.y - .1346*q.z, .1346*q.y + .9909*q.z);
}

float portIndex(float x) {
    return clamp(floor(x / 1.34 + 2.), 0., 3.);
}

vec2 housing(vec3 p) {
    vec3 q = lidSpace(p);
    float cover = extrude(rounded(q.xz, vec2(11.25, 5.95), .38), abs(q.y) - .51, .055);
    // The lower shell retreats under the lip for the first 34 mm, then runs
    // parallel to the desk. A second incline sets the sides in from the lid.
    float ramp = .14 + .32 * max(-p.z - 9.40, 0.);
    float side = (abs(p.x) - 9.98 - .39*p.y) * .93;
    float bottom = max((ramp - p.y)*.95, q.y + .46);
    float tray = extrude(max(side, abs(p.z + 6.67) - 6.04), bottom, .09);
    vec2 part = nearer(vec2(cover, COVER), tray, WHITE);
    part = nearer(part, block(p - vec3(0., 3.26, -1.1), vec3(10.76, .44, .29), .06), WHITE);

    // Broad rear crossbar and its recessed controls, seen from the back.
    float bar = extrude(rounded(p.xz, vec2(11.25, 1.08), .34), abs(p.y - 1.96) - 1.93, .07);
    vec2 face = p.xy - vec2(0., 1.57);
    float dc = length(face + vec2(4.12, 0.));
    float mesh = length(face - vec2(4.12, 0.));
    float reset = length(face + vec2(6.56, 0.));
    float holes = min(rounded(face, vec2(2.72, .62), .065), min(dc - .25, reset - .095));
    bar = max(bar, -max(holes, -.18 - p.z));
    bar = max(bar, -max(min(dc, mesh) - .45, .96 - p.z));
    part = nearer(part, bar, PANEL);
    part = nearer(part, extrude(mesh - .26, abs(p.z - 1.) - .074, .026), WHITE);
    part = nearer(part, extrude(dc - .074, abs(p.z - .32) - .40, .025), STEEL);

    // Four RJ45 wells share a bezel. The locking tab is below the eight contacts.
    vec3 well = vec3(face.x - (portIndex(p.x) - 1.5)*1.34, face.y, p.z);
    float slot = min(rounded(well.xy - vec2(0., .115), vec2(.614, .465), .024),
                     rounded(well.xy + vec2(0., .36), vec2(.32, .22), .02));
    float insert = block(well - vec3(0., 0., .38), vec3(.67, .62, .60), .018);
    insert = max(insert, -max(slot, .025 - well.z));
    part = nearer(part, insert, JACK);
    float pin = well.x - (clamp(floor(well.x / .102), -4., 3.) + .5) * .102;
    vec3 contact = vec3(pin, well.y - .31 - .37*well.z, well.z - .42);
    return nearer(part, block(contact, vec3(.023, .022, .38), .012), GOLD);
}

vec2 scene(vec3 p) {
    // Distance to the next slab bounds the march even when its details are skipped.
    float above = max(p.y - 4., p.z - 1.1);
    vec2 part = above > .65 ? vec2(above, WHITE) : housing(p);
    float axis = (clamp(floor(p.x / 6.4), -2., 1.) + .5) * 6.4;
    vec3 a = p - vec3(axis, 0., 1.58);
    // Flat folding blades have a shallow bevel on the top, not a domed tip.
    float blade = rounded(a.xz, vec2(1.005, .53 - .006*(a.y - 12.)), .145);
    float ends = max(4.71 - a.y, (a.y - 20.88 + .32*max(0., .38 - a.z))*.95);
    part = nearer(part, extrude(blade, ends, .06), SHAFT);
    float hingeBounds = max(max(abs(a.x) - 1.07, abs(a.z) - .76), abs(p.y - 3.8) - 1.02);
    if (hingeBounds > .65) {
        part.x = min(part.x, hingeBounds);
        return part;
    }
    // The two moulding holes face the underside. The rear face is solid.
    float bracket = block(a - vec3(0., 3.42, -.06), vec3(1.055, .64, .69), .095);
    vec3 voids = vec3(abs(a.x) - .57, a.y - 3.07, a.z - .07);
    bracket = max(bracket, -block(voids, vec3(.28, .45, .36), .048));
    part = nearer(part, bracket, WHITE);
    float pivot = extrude(length(a.yz - vec2(4.24, 0.)) - .54, abs(a.x) - 1.022, .055);
    pivot = max(pivot, -block(a - vec3(0., 4.36, -.52), vec3(.21,.105,.14), .022));
    part = nearer(part, pivot, WHITE);
    float joint = block(a - vec3(0., 4.61, 0.), vec3(.86, .19, .4), .05);
    return nearer(part, joint, WHITE);
}

vec3 normal(vec3 p, float e) {
    vec2 k = vec2(e, -e);
    return normalize(k.xyy*scene(p+k.xyy).x + k.yyx*scene(p+k.yyx).x
                   + k.yxy*scene(p+k.yxy).x + k.xxx*scene(p+k.xxx).x);
}

// Short, soft self-shadows. No ground plane or painted shadow behind the model.
float visibility(vec3 origin, vec3 light) {
    float travel = .055;
    float lit = 1.;
    float previous = 1e4;
    for (int i = 0; i < 22; i++) {
        float h = scene(origin + light*travel).x;
        // Closest approach between two distance samples avoids stepped penumbrae.
        float y = h*h/(2.*previous);
        float d = sqrt(max(0., h*h - y*y));
        lit = min(lit, 4.*d/max(.01, travel - y));
        previous = max(.001, h);
        travel += clamp(.64*h, .045, 1.8);
        if (lit < .01 || travel > 21.) break;
    }
    return smoothstep(0., 1., lit);
}

float ambient(vec3 p, vec3 n) {
    float shade = 0.;
    for (int i = 1; i <= 4; i++) {
        float h = .055 + .13*float(i*i);
        shade += max(0., 1. - scene(p + n*h).x/h);
    }
    return clamp(1. - .19*shade, .25, 1.);
}

// Circular through-holes and blind dimples use the same tooling pitch. At
// grazing angles blend towards the open area instead of aliasing into stripes.
float vents(vec2 surface, float footprint) {
    vec2 grid = surface / .405 + vec2(.5, 0.);
    vec2 cell = floor(grid + .5);
    if (abs(cell.x - .5) > 26.5 || abs(cell.y) > 13.) return 1.;
    vec2 uv = grid - cell;
    bool open = abs(cell.x - .5) < 25. && cell.y > -12.
        && (cell.y >= -1. || cell.x > 3. || (cell.x < -2. && (cell.x >= -10. || cell.y >= -3.)));
    float blur = clamp(footprint / .405, .025, .19);
    float radius = .135 + .055*smoothstep(-13.,7.,cell.y);
    float dotMask = 1. - smoothstep(radius-blur, radius+blur, length(uv));
    float edge = 1. - smoothstep(.20-blur, .20+blur, length(uv - vec2(.015, -.04)));
    float detail = 1. + .22*edge - (open ? 1.18 : .39)*dotMask;
    return mix(detail, open ? .915 : .995, smoothstep(.06, .16, footprint));
}

// Staggered slots on the flat part of the lower shell, before the front rake.
float underside(vec2 p, float pixel) {
    float row = round((p.y+1.15)/.385);
    if (row < -21. || row > 0. || abs(p.x) > 8.86) return 1.;
    vec2 cell = vec2(mod(p.x + .55*mod(row,2.), 1.1) - .55, p.y+1.15-.385*row);
    float slot = rounded(cell, vec2(.43, .086), .074);
    float aa = clamp(pixel*.4, .015, .12);
    return .15 + .85*smoothstep(-aa, aa, slot);
}

vec3 plastic(vec3 p, vec3 n, vec3 eye, vec3 key, vec3 fill, float material, float pixel) {
    float ao = ambient(p, n);
    float diffuse = max(dot(n, key), 0.);
    float lit = diffuse > .01 ? visibility(p + n*.035, key) : 0.;
    float highlight = pow(max(dot(n, normalize(eye + key)), 0.), 22.);
    float rim = pow(1. - clamp(dot(n, eye), 0., 1.), 3.);
    vec3 light = mix(vec3(.24, .25, .27), vec3(.57, .60, .65), n.y*.5 + .5) * ao;
    light += vec3(.55, .54, .51) * lit * diffuse;
    light += vec3(.085, .087, .09) * smoothstep(2., 22., p.y) * ao;
    light += vec3(.135, .155, .20) * max(0., dot(n, fill)) * ao;
    vec3 albedo = vec3(.86, .865, .875);
    vec3 glow = vec3(0.);
    if (material == WHITE && p.y < 3.2 && p.z < -.8) {
        albedo *= .93;
        if (n.y < -.99 && p.y < .22) albedo *= underside(p.xz, pixel);
    }
    if (material == WHITE && abs(p.y-4.36) < .095 && abs(p.z-1.2) < .035) albedo *= .14;
    if (material == COVER) {
        vec3 q = lidSpace(p);
        if (n.y > .8) {
            float footprint = .52 * pixel / max(.08, dot(n, eye));
            albedo *= vents(q.xz, footprint);
            // NFC mark at the right front of the Chinese version.
            vec2 uv = vec2((-q.x - 8.7)/2., (q.z + 5.65)/.78);
            if (all(greaterThan(uv,vec2(0.))) && all(lessThan(uv,vec2(1.))))
                albedo *= 1. - .46 * texture(print, vec2(uv.x*.125, .65+uv.y*.20)).a;
        } else if (q.z < -5.89 && n.z < -.7) {
            float lens = rounded(q.xy, vec2(.80, .10), .095);
            float aa = max(.012, pixel*.38);
            float glass = 1. - smoothstep(-aa, aa, lens);
            albedo = mix(albedo, vec3(.085, .12, .17), 1. - smoothstep(.015, .045 + aa, lens));
            if (lamp > .5) {
                vec3 tint = lamp > 1.5 ? vec3(1., .29, .008) : vec3(.003, .21, 1.);
                float core = 1. - smoothstep(-.085-aa*.55, -.02+aa*.55, lens);
                glow = tint*(2.2*glass + .60*exp(-8.*max(0.,lens))) + .34*core;
            }
        }
    } else if (material == PANEL && n.y > .95 && abs(p.x) < 1.65 && abs(p.z) < .64) {
        vec2 uv = vec2(.5 - p.x/16., .75 + p.z/4.);
        albedo *= 1. - .38*texture(print, uv).a;
    } else if (material == PANEL && p.z > 1.04 && n.z > .8 && abs(p.x) < 8. && p.y < .92) {
        vec2 uv = vec2(p.x/16. + .5, p.y/3.9);
        albedo *= 1. - .57*texture(print, uv).a;
    } else if (material == JACK) {
        float id = portIndex(p.x);
        albedo = vec3(.016,.020,.030);
        float lip = smoothstep(.84, .98, p.z);
        if (link[int(id)] > .5) glow = vec3(.0,.13,.078)*lip;
        if (abs(id - pick) < .5) glow = vec3(.012,.21,.93)*(.055+.945*lip);
    } else if (material == GOLD) {
        albedo = vec3(.94, .63, .20);
    } else if (material == STEEL) {
        albedo = vec3(.58, .61, .64);
    } else if (material == SHAFT) {
        float seam = abs(abs(p.z - 1.58) - .05);
        albedo *= 1. - .14*(1.-smoothstep(.01, .037, seam))*step(.85, abs(n.x));
    }
    float spec = material == GOLD || material == STEEL ? .55 : .085;
    vec3 linear = (albedo*light + spec*lit*highlight + .054*rim*ao)*mix(1., .87, dark);
    // Gentle highlight roll-off keeps the white shell distinct on a white page.
    vec3 shoulder = max(linear - .76, vec3(0.));
    linear = min(linear, vec3(.76)) + .18*(1. - exp(-shoulder/.18));
    return pow(clamp(linear + glow, 0., 1.), vec3(1./2.2));
}

vec4 trace(vec3 origin, vec3 ray, vec3 key, vec3 fill, float pixel) {
    vec3 a = (vec3(-11.4, -.1, -13.3) - origin) / ray;
    vec3 b = (vec3(11.4, 21., 2.4) - origin) / ray;
    vec3 entry = min(a, b), exitAt = max(a, b);
    float travel = max(max(entry.x, entry.y), entry.z);
    float limit = min(min(exitAt.x, exitAt.y), exitAt.z);
    float tolerance = max(.002, .095*pixel);
    for (int i = 0; i < 108 && travel < limit; i++) {
        vec3 p = origin + ray*travel;
        vec2 part = scene(p);
        if (part.x < tolerance) {
            vec3 n = normal(p, max(.005, .24*pixel));
            return vec4(plastic(p, n, -ray, key, fill, part.y, pixel), 1.);
        }
        travel += part.x * .89;
    }
    return vec4(0.);
}

void main() {
    vec3 outward = vec3(sin(rot.x), 0., cos(rot.x));
    vec3 right = vec3(outward.z, 0., -outward.x);
    vec3 view = outward*cos(rot.y) + vec3(0., sin(rot.y), 0.);
    vec3 up = cross(view, right);
    // The studio lights stay above and beside the viewer as the router turns.
    vec3 key = normalize(outward*.69 - right*.55 + vec3(0., .87, 0.));
    vec3 fill = normalize(outward*.23 + right + vec3(0., .38, 0.));
    vec3 origin = vec3(0., 10., -5.4) + 120.*view;
    float pixel = frame.z / res.y;
    int samples = quality > .5 ? 2 : 1;
    vec4 sum = vec4(0.);
    for (int y = 0; y < samples; y++) {
        for (int x = 0; x < samples; x++) {
            vec2 jitter = (vec2(x, y) + .5) / float(samples) - .5;
            vec2 uv = frame.xy + (gl_FragCoord.xy + jitter - .5*res) * pixel;
            vec3 ray = normalize(-120.*view + right*uv.x + up*uv.y);
            sum += trace(origin, ray, key, fill, pixel);
        }
    }
    color = sum / float(samples*samples);
}
