from pathlib import Path
import sys,json,subprocess, math,tempfile,os,struct
import numpy as np,cv2
workspace = tempfile.TemporaryDirectory()
root = Path(workspace.name)
manifest = Path(__file__).resolve().parents[2] / 'skills/projection-check/cli/Cargo.toml'
binary = os.environ.get('PROJECTION_CHECK_BIN')
baseline = os.environ.get('PROJECTION_CHECK_BASELINE')
command = [binary] if binary else [
    'cargo', 'run', '--quiet', '--release', '--locked', '--manifest-path', str(manifest), '--'
]
compared = 0
symmetric_peer_differences = []

def equivalent(actual, expected, path='$', *, symmetric_peers=False):
    if isinstance(expected, dict):
        assert isinstance(actual, dict) and actual.keys() == expected.keys(), (path, actual.keys(), expected.keys())
        for key in expected:
            equivalent(actual[key], expected[key], f'{path}.{key}', symmetric_peers=symmetric_peers)
    elif isinstance(expected, list):
        if symmetric_peers and path.endswith('.direct_peers') and actual != expected:
            assert isinstance(actual, list) and actual == sorted(set(actual))
            symmetric_peer_differences.append((path, actual, expected))
            return
        assert isinstance(actual, list) and len(actual) == len(expected), (path, len(actual), len(expected))
        for index, (got, want) in enumerate(zip(actual, expected)):
            equivalent(got, want, f'{path}[{index}]', symmetric_peers=symmetric_peers)
    elif isinstance(expected, float):
        assert isinstance(actual, (float, int)) and math.isclose(actual, expected, rel_tol=1e-11, abs_tol=1e-10), (path, actual, expected)
    else:
        assert actual == expected, (path, actual, expected)

def invoke(*args, symmetric_peers=False):
    global compared
    result = json.loads(subprocess.check_output([*command, *args]))
    if baseline:
        expected = json.loads(subprocess.check_output([sys.executable, baseline, *args]))
        equivalent(result, expected, symmetric_peers=symmetric_peers)
        compared += 1
    return result

def run(mode,groups,masks=(),sil=None,blank=False,flags=(),draw_groups=None,**settings):
    scene=dict(families=groups,occluders=masks,**settings)
    im=np.zeros((400,400),np.uint8)
    for g in (groups if draw_groups is None else draw_groups):
        for p,q in g['edges']:
            cv2.line(im,tuple(np.rint(p).astype(int)),tuple(np.rint(q).astype(int)),255,2)
    for mask in masks: cv2.fillPoly(im,[np.array(mask,np.int32)],80)
    if blank: im[:]=0
    if sil: scene['silhouette']=sil
    cv2.imwrite(str(root/'test.png'),im)
    (root/'scene.json').write_text(json.dumps(scene))
    return invoke(mode, str(root/'test.png'), '--scene', str(root/'scene.json'), *flags)
def iso(axes):
    groups=[]
    for angle in axes:
        d=np.array([math.cos(math.radians(angle)), math.sin(math.radians(angle))])
        n=np.array([-d[1],d[0]])
        edges=[]
        for offset in [-50,0,50]:
            center=200+n*offset
            edges.append([(center-d*140).tolist(),(center+d*140).tolist()])
        groups.append(dict(name=str(angle),edges=edges))
    return groups
assert run('isometric',iso([13,73,133]))['status']=='consistent'
assert run('isometric',iso([13,73,145]))['status']=='inconsistent'
assert run('isometric',iso([13,73,133]),blank=True)['status']=='insufficient'
assert run('isometric',iso([126,18.6,90]),ground_axes_deg=[54,161.4])['status']=='consistent'
assert run('isometric',iso([120,18.6,90]),ground_axes_deg=[54,161.4])['status']=='inconsistent'
g=dict(name='depth',kind='finite',edges=[[[20,140],[60,80]],[[100,140],[100,80]],[[180,140],[140,80]]])
m=[[[80,90],[120,90],[120,105],[80,105]],[[80,100],[120,100],[120,110],[80,110]]]
sil=[[20,80],[180,80],[180,150],[20,150]]
r=run('perspective',[g],m,sil)
assert r['status']=='consistent' and np.allclose(r['families'][0]['vanishing_point'],[100,20])
edge=r['families'][0]['edges'][1]
assert np.allclose([edge['hidden_px'],edge['visible_px']],[20,40]) and r['area']['hidden_px2']==41*21
full=[[[0,0],[399,0],[399,399],[0,399]]]
r=run('perspective',[g],full,sil)
assert r['status']=='insufficient' and r['area']['hidden_fraction']==1
assert run('detect',[g])['candidates']
g['edges'].append([[80,80],[150,100]])
assert run('perspective',[g])['status']=='inconsistent'
print('PASS rotated and distorted axes, blank input, known VP, overlapping and full occlusion, pixel area, detection, wrong convergence')
g['edges'].pop()
def family(name, vp, starts):
    return dict(name=name,kind='finite',edges=[[p,((np.array(p)+np.array(vp))/2).tolist()] for p in starts])
h=family('width',[380,25],[[40,200],[100,220],[150,270]])
j=family('height',[210,370],[[25,40],[120,70],[170,50]])
for groups in ([g,h],[g,h,j]):
    assert run('perspective',groups)['status']=='consistent'
assert run('perspective',[g,g])['status']=='inconsistent'
print('PASS two and three finite points and coincident direction families')

# Five exposed fragments have less than 8 px each. Together they support one line.
def rectangle(x0, y0, x1, y1):
    return [[x0,y0],[x1,y0],[x1,y1],[x0,y1]]

single = dict(name='width',kind='parallel',edges=[[[100,100],[150,100]]])
stripes = [rectangle(x,90,x+4,110) for x in (106,116,126,136,146)]
partial = run('perspective',[single],stripes)['families'][0]
assert partial['usable'] == 1
fragments = partial['edges'][0]['visible_spans']
assert len(fragments)==5 and all(s['length_px']<8 for s in fragments)
almost_hidden = run('perspective',[single],[rectangle(106,90,150,110)])
assert almost_hidden['families'][0]['usable']==0
mask_only = run('perspective',[single],stripes,draw_groups=[])
assert mask_only['families'][0]['usable']==0

noisy = dict(name='depth',kind='finite',edges=[*g['edges'], [[80,80],[150,100]]])
family_report = run('perspective',[noisy])['families'][0]
assert np.allclose(family_report['vanishing_point'], [100,20])
assert [e['edge'] for e in family_report['residuals'] if not e['inlier']] == [3]
assert family_report['sensitivity']['finite_refits']==3

bounded = run('perspective',[g],m,sil,flags=['--boundary-px','2'])['area']
low, high = bounded['hidden_fraction_range']
assert low < bounded['hidden_fraction'] < high
annotated = dict(name='horizontal',kind='parallel',edges=[[[30,100],[150,102]],[[30,180],[150,182]]])
observed = dict(name='horizontal',edges=[[[30,101],[150,101]],[[30,181],[150,181]]])
original = run('perspective',[annotated],draw_groups=[observed])['families'][0]
refined = run('perspective',[annotated],draw_groups=[observed],flags=['--refine'])['families'][0]
axis_error=lambda f: min(f['axis_deg'],180-f['axis_deg'])
assert axis_error(refined) < axis_error(original)
print('PASS cumulative fragment support, mask-only rejection, robust VP, boundary range, subpixel refinement')

scaled = iso([13,73,133])
for group in scaled:
    group['reference'] = dict(edge=0,length=2)
assert run('isometric', scaled, scale_tolerance_pct=1)['status']=='consistent'
scaled[0]['reference']['length'] = 3
assert run('isometric', scaled, scale_tolerance_pct=1)['status']=='inconsistent'
print('PASS equal and unequal projected scales using known lengths')

def spacing_row(bounds, mode="isometric", masks=(), blank=False, **options):
    members = [[[x, 120] for x in item] if item else None for item in bounds]
    drawn = [{"edges": [[[x, 90], [x, 150]] for item in bounds if item for x in item]}]
    row = dict(name="bays", baseline=[[10,120],[270,120]], members=members, **options)
    return run(mode, [], masks, blank=blank, draw_groups=drawn, spacing=[row])["spacing"][0]

windows = [[20,40], [70,90], [120,140], [170,190]]
r = spacing_row(windows, tolerance_pct=2)
assert [v["center_px"] for v in r["intervals"]] == [50,50,50]
assert [v["clear_px"] for v in r["intervals"]] == [30,30,30]
assert r["clear_spacing"]["status"] == "consistent"
widths = spacing_row([[20,40],[65,95],[120,140],[175,185]], tolerance_pct=2)
assert widths["center_spacing"]["status"] == "consistent"
assert widths["clear_spacing"]["status"] == "inconsistent"
hidden = spacing_row(windows, masks=[rectangle(67,110,94,130)])
assert hidden["unavailable_members"] == [1] and len(hidden["intervals"]) == 1
unknown = spacing_row([[20], None, [120], [170]])
assert [g["members"] for g in unknown["intervals"]] == [[2,3]]
blocked = spacing_row(windows, masks=[rectangle(100,110,110,130)])
assert blocked["obscured_pairs"] == [[1,2]]
assert spacing_row(windows, blank=True)["intervals"] == []
def projected(x):
    return 10 + x/(1+x/300)
posts = [[projected(x)] for x in (0,50,100,150)]
p = spacing_row(posts,"perspective",vanishing_point=[310,120],tolerance_pct=1,
                reference={"member_pair":[0,2],"length":2,"unit":"m"})
assert p["unit"] == "m" and np.allclose([v["center"] for v in p["intervals"]],1)
raw = [v["center_px"] for v in p["intervals"]]
assert raw[0] > raw[1] > raw[2] and p["center_spacing"]["status"]=="consistent"
assert spacing_row(posts,"perspective")["status"] == "projected_only"
projected_windows = [[projected(x), projected(x+20)] for x in (0,50,100,150)]
p = spacing_row(projected_windows,"perspective",vanishing_point=[310,120],tolerance_pct=1)
assert np.allclose([v["center"] for v in p["intervals"]],50)
assert np.allclose([v["clear"] for v in p["intervals"]],30)
print("PASS spacing: pitch, clear gap, perspective, scale, nonuniform widths, masked and missing members")

uncalibrated = spacing_row(windows, masks=[rectangle(67,110,94,130)],
                           reference={"member_pair":[0,1],"length":1,"unit":"m"})
assert uncalibrated["unit"] == "px" and uncalibrated["calibration"] == "reference unavailable"

# Filled posts exercise center-role tracking even when their centers have no Canny edge.
centers = [40, 100, 160, 220]
filled = [{"edges": [[[x, 80], [x, 165]] for c in centers for x in range(c-7, c+8)]}]
def post_row(marks, role, drawn):
    row = dict(name="posts", baseline=[[10,120],[260,120]], parallel=True,
               members=[[[x,120]] for x in marks], landmark_role=role)
    return run("perspective", [], draw_groups=drawn, spacing=[row])["spacing"][0]

assert len(post_row(centers, "center", filled)["intervals"]) == 3
wrong_role = post_row([40, 100, 153, 220], "center", filled)
assert wrong_role["unavailable_members"] == [2]
assert len(post_row([c-8 for c in centers], "leading", filled)["intervals"]) == 3
dots = [{"edges": [[[x,119],[x,121]] for x in centers]}]
assert not post_row(centers, "center", dots)["intervals"]
print("PASS tracked sides, center and leading roles, mixed-role rejection, point-texture rejection")

# A tapered circular section with stripes painted at known angular intervals.
angles = np.arange(-60, 61, 20)
reference_radius = 145
marks = [[200 + reference_radius * np.sin(np.radians(a)), 200] for a in angles]
surface = dict(name="circular vessel", y=200, ridge="bright", marks=marks,
               contours=[[170, 65, 335], [200, 55, 345], [230, 45, 355]])
yy, xx = np.indices((400, 400))
radius = reference_radius + (yy - 200) / 3
theta = np.arcsin(np.clip((xx - 200) / radius, -1, 1))
phase = (theta + np.radians(10)) % np.radians(20) - np.radians(10)
pattern = np.uint8(40 + 160 * np.exp(-0.5 * (phase * reference_radius / 2.5)**2))

def surface_run(gray, band, masks=(), *, symmetric_peers=False):
    cv2.imwrite(str(root/'vase.png'), gray)
    spec = root/'band.json'
    spec.write_text(json.dumps(dict(surface_bands=[band], occluders=masks)))
    return invoke('surface', str(root/'vase.png'), '--scene', str(spec),
                  symmetric_peers=symmetric_peers)['surface_bands'][0]

# Direct and reflected scores can tie at float32 precision for symmetric tiles.
circular = surface_run(pattern, surface, symmetric_peers=True)
assert len(circular['intervals']) == 6
assert np.allclose([v['arc_deg'] for v in circular['intervals']], 20, atol=0.6)
assert circular['intervals'][0]['image_px'] < circular['intervals'][2]['image_px']
assert not surface_run(np.full_like(pattern, 80),surface)['intervals']
assert not surface_run(pattern, dict(surface,ridge="dark"))['intervals']
masked = surface_run(pattern, surface, [rectangle(215,190,230,210)])
assert masked['pair_checks'][3]['reason'] == 'occluded'
missing = surface_run(pattern, dict(surface, marks=[*marks[:3],None,*marks[4:]]))
assert len(missing['intervals']) == 4
print("PASS tapered surface tracking, known arc spacing, blank/wrong motifs, masked and missing repeats")

# Horizontal reflections and omitted landmarks must leave raw measurements available.
assert not any(g['flags'] for g in circular['intervals'])
double_pitch = surface_run(pattern, dict(surface, marks=marks[:3] + marks[4:]))
flagged = [g for g in double_pitch['intervals'] if 'suspected_missing_repeat' in g['flags']]
assert len(flagged) == 1 and flagged[0]['members'] == [2,3]
assert abs(flagged[0]['pitch_ratio'] - 2) < 0.05
assert [2,3] not in double_pitch['regular_intervals']

motifs = pattern.copy()
for idx,a in enumerate(angles):
    distance = (theta - np.radians(a)) * radius
    side = -1 if idx == 3 else 1
    hook = (side * distance > 0) & (side * distance < 13) & (yy >= 211) & (yy <= 216)
    motifs[hook] = 200
reviewed = surface_run(motifs, surface)
assert [m['member'] for m in reviewed['motif_checks'] if m['status']=='suspected_mirror'] == [3]
assert all(3 not in pair for pair in reviewed['regular_intervals'])
print("PASS reflected motif, symmetric controls, double pitch and retained raw measurements")

# A different vessel, pitch and noise realization exercise the packaged image path.
noise = np.random.default_rng(20261203).normal(0, 25, motifs.shape)
noisy_motifs = np.uint8(np.clip(motifs.astype(float) + noise, 0, 255))
noisy_review = surface_run(noisy_motifs, surface)
assert [m['member'] for m in noisy_review['motif_checks'] if m['status']=='suspected_mirror'] == [3]
noisy_normal = np.uint8(np.clip(pattern.astype(float) + noise, 0, 255))
assert not any(g['flags'] for g in surface_run(noisy_normal,surface)['intervals'])
print("PASS moderate Gaussian noise: mirror localization and symmetric control")

# Impulses interrupt raw traces; known stripes should remain measurable after repair.
rng = np.random.default_rng(912)
impulses = rng.random(pattern.shape)
salt_pattern = pattern.copy()
salt_pattern[impulses < 0.04] = 0
salt_pattern[impulses > 0.96] = 255
strong_pattern = np.uint8(np.clip(pattern.astype(float) + rng.normal(0,50,pattern.shape),0,255))
for damaged in (salt_pattern, strong_pattern):
    recovered = surface_run(damaged, surface)
    assert len(recovered['intervals']) == 6
    assert not any(g['flags'] for g in recovered['intervals'])
    assert np.allclose([g['arc_deg'] for g in recovered['intervals']],20,atol=1.5)
print("PASS strong Gaussian and impulse noise: recovered spacing and no spurious warnings")

# A local break in the center stem leaves the surrounding reflected hook intact.
broken_stem = motifs.copy()
cx, cy = np.rint(marks[3]).astype(int)
broken_stem[cy-2:cy+3,cx-7:cx+8] = 40
shape_review = surface_run(broken_stem, surface)
assert shape_review['tracks'][3] is None
assert shape_review['motif_checks'][3]['status'] == 'suspected_mirror'
assert shape_review['motif_checks'][3]['method'] == 'registered_shape'
assert all(3 not in g['members'] for g in shape_review['intervals'])
print("PASS reflected shape with interrupted trace and no inferred interval")

# A break across the entire row removes the directional tracks but leaves
# independent image samples of the off-axis hook on each painted repeat.
broken_row = motifs.copy()
broken_row[cy-5:cy+6] = 40
perturbed = np.uint8(np.clip(broken_row.astype(float) + rng.normal(0,50,broken_row.shape),0,255))
split_review = surface_run(perturbed, surface)
assert split_review['motif_checks'][3].get('method') == 'split_sample_shape'
assert [m['member'] for m in split_review['motif_checks'] if m['status']=='suspected_mirror']==[3]
assert not split_review['intervals']
masked_review = surface_run(perturbed, surface,[rectangle(int(cx)-7,int(cy)-18,int(cx)+15,int(cy)+18)])
assert masked_review['motif_checks'][3]['status']!='suspected_mirror'
print("PASS split-sample mirror review without interval evidence and with an occluded target")

png = str(root / 'test.png')
scene = root / 'invalid.json'
narrow = root / 'narrow.pgm'
narrow.write_bytes(b'P5\n1 20\n255\n' + b'\x00' * 20)
invalid_surface = json.dumps({'surface_bands': [
    dict(name='narrow', y=10, ridge='bright', contours=[[0, 0, 0], [19, 0, 0]], marks=[])
]})
for args, content, error in (
    (('detect', png, '--boundary-px', '33'), None, 'boundary-px'),
    (('detect', str(root / 'missing.png')), None, 'could not be decoded'),
    (('isometric', png), None, 'Supply --scene'),
    (('perspective', png, '--scene', str(scene), '--tolerance', '30'), '{}', 'tolerance'),
    (('perspective', png, '--scene', str(scene)), '{', 'Projection check failed'),
    (('perspective', png, '--scene', str(scene)), '{"occluders":[[[0,0],[400,10],[0,10]]]}',
     'Coordinates must be inside the image'),
    (('perspective', png, '--scene', str(scene)), '{"silhouette":null}', 'Projection check failed'),
    (('surface', png, '--scene', str(scene)), '{}', 'surface mode requires surface bands only'),
    (('surface', str(narrow), '--scene', str(scene)), invalid_surface, 'invalid surface contours'),
):
    if content is not None:
        scene.write_text(content)
    result = subprocess.run([*command, *args], capture_output=True, text=True)
    assert result.returncode == 2 and not result.stdout and error in result.stderr, (args, result)
help_text = subprocess.check_output([*command, '--help'], text=True)
assert all(value in help_text for value in ('detect', 'perspective', 'isometric', 'surface', '--boundary-px', '--refine'))
print("PASS CLI help and invalid image, scene, tolerance, boundary and polygons")

blank = np.zeros((30, 20), np.uint8)
blank_path = root / 'blank.png'
cv2.imwrite(str(blank_path), blank)
assert invoke('detect', str(blank_path)) == {'mode': 'detect', 'size': [20, 30], 'candidates': []}
jpeg = cv2.imencode('.jpg', blank)[1].tobytes()
exif = b'Exif\0\0MM\0*\0\0\0\x08' + struct.pack('>HHHIHHI', 1, 0x112, 3, 1, 6, 0, 0)
rotated = root / 'display rotated.jpg'
rotated.write_bytes(jpeg[:2] + b'\xff\xe1' + struct.pack('>H', len(exif) + 2) + exif + jpeg[2:])
assert invoke('detect', str(rotated)) == {'mode': 'detect', 'size': [30, 20], 'candidates': []}
print("PASS EXIF display orientation and blank line detection")
if baseline:
    for path, actual, expected in symmetric_peer_differences:
        print(f"Symmetric direct-peer tie at {path}: Rust {actual}, Python {expected}")
    print(f"PASS Python/Rust reports across {compared} fixtures, "
          f"with {len(symmetric_peer_differences)} symmetric direct-peer diagnostic differences")
