//! Drive `projection-check mcp` over stdio with synthetic fixtures.
use opencv::{core::*, imgcodecs, imgproc};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

const BINARY: &str = env!("CARGO_BIN_EXE_projection-check");

struct Fixture {
    base: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("mcp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        Self { base, root }
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        fs::write(self.root.join(name), contents).unwrap();
    }

    fn image(&self, name: &str, image: &Mat) {
        self.write(name, encode(".png", image));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn canvas(width: i32, height: i32, shade: f64) -> Mat {
    Mat::new_rows_cols_with_default(height, width, CV_8UC1, Scalar::all(shade)).unwrap()
}

fn encode(extension: &str, image: &Mat) -> Vec<u8> {
    let mut bytes = Vector::<u8>::new();
    imgcodecs::imencode_def(extension, image, &mut bytes).unwrap();
    bytes.to_vec()
}

fn draw(image: &mut Mat, edges: &Value) {
    for edge in edges.as_array().unwrap() {
        let at = |i: usize| {
            let axis = |j: usize| edge[i][j].as_i64().unwrap() as i32;
            Point::new(axis(0), axis(1))
        };
        imgproc::line(image, at(0), at(1), Scalar::all(0.), 2, imgproc::LINE_AA, 0).unwrap();
    }
}

fn isometric(fixture: &Fixture) -> Value {
    let families = json!([
        {"name":"right","edges":[[[40,100],[144,40]],[[40,160],[144,100]]]},
        {"name":"left","edges":[[[176,40],[280,100]],[[176,100],[280,160]]]},
        {"name":"up","edges":[[[140,130],[140,220]],[[180,130],[180,220]]]}
    ]);
    let mut image = canvas(320, 240, 255.);
    for family in families.as_array().unwrap() {
        draw(&mut image, &family["edges"]);
    }
    fixture.image("isometric.png", &image);
    json!({
        "families": families,
        "occluders": [[[80,60],[100,60],[100,90],[80,90]]],
        "silhouette": [[40,40],[280,40],[280,220],[40,220]],
        "spacing": [{"name":"posts","baseline":[[120,175],[200,175]],
                     "members":[[[140,175]],[[180,175]]]}]
    })
}

fn perspective(fixture: &Fixture) -> Value {
    let edges = json!([
        [[20, 140], [60, 80]],
        [[100, 140], [100, 80]],
        [[180, 140], [140, 80]]
    ]);
    let mut image = canvas(200, 160, 255.);
    draw(&mut image, &edges);
    fixture.image("perspective.png", &image);
    json!({"families":[{"name":"depth","kind":"finite","edges":edges}]})
}

fn surface(fixture: &Fixture) -> Value {
    let mut image = canvas(280, 200, 90.);
    let marks: Vec<_> = (-2..=2)
        .map(|k| {
            let x = (140. + 100. * (f64::from(k) * 18f64.to_radians()).sin()).round() as i32;
            let stripe = Rect::new(x - 1, 0, 3, 200);
            imgproc::rectangle(
                &mut image,
                stripe,
                Scalar::all(220.),
                imgproc::FILLED,
                imgproc::LINE_8,
                0,
            )
            .unwrap();
            json!([x, 100])
        })
        .collect();
    fixture.image("surface.png", &image);
    json!({"surface_bands":[{"name":"stripes","y":100,"contours":[[60,40,240],[140,40,240]],
                             "ridge":"bright","marks":marks}]})
}

fn cli(fixture: &Fixture, arguments: &[&str]) -> Value {
    let output = Command::new(BINARY)
        .args(arguments)
        .current_dir(&fixture.root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Client {
    fn spawn(root: &Path) -> Self {
        Self::spawn_with_pixel_limit(root, None)
    }

    fn spawn_with_pixel_limit(root: &Path, limit: Option<&str>) -> Self {
        let mut command = Command::new(BINARY);
        let key = "OPENCV_IO_MAX_IMAGE_PIXELS";
        match limit {
            Some(limit) => command.env(key, limit),
            None => command.env_remove(key),
        };
        let mut child = command
            .args(["mcp", "--root"])
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            id: 0,
        }
    }

    fn initialized(root: &Path) -> Self {
        let mut client = Self::spawn(root);
        client.initialize();
        client
    }

    fn initialize(&mut self) {
        let reply = self.request(
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},
                   "clientInfo":{"name":"test","version":"1"}}),
        );
        let result = &reply["result"];
        assert_eq!(result["protocolVersion"], "2025-11-25");
        assert_eq!(result["serverInfo"]["name"], "projection-check");
        assert_eq!(result["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(result["capabilities"]["tools"].is_object());
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input.as_mut().unwrap(), "{message}").unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
        let mut line = String::new();
        assert!(self.output.read_line(&mut line).unwrap() > 0, "closed");
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], self.id);
        reply
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name":name,"arguments":arguments}));
        assert!(reply["result"].is_object(), "{reply}");
        reply["result"].clone()
    }

    fn report(&mut self, name: &str, arguments: Value) -> Value {
        let result = self.call(name, arguments);
        assert_ne!(result["isError"], true, "{result}");
        result["structuredContent"].clone()
    }

    fn error(&mut self, name: &str, arguments: Value) -> String {
        let result = self.call(name, arguments);
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    fn close(mut self) {
        self.input.take();
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn tool_results_match_the_cli() {
    let fixture = Fixture::new("parity");
    let mut client = Client::initialized(&fixture.root);

    let listed = client.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["projection_detect", "projection_measure"]);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["outputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
    }
    let schema = tools[1]["inputSchema"].to_string();
    for mode in ["isometric", "perspective", "surface"] {
        assert!(schema.contains(mode), "{schema}");
    }

    for (mode, scene) in [
        ("isometric", isometric(&fixture)),
        ("perspective", perspective(&fixture)),
        ("surface", surface(&fixture)),
    ] {
        let image = format!("{mode}.png");
        fixture.write("scene.json", scene.to_string());

        let detected = client.report("projection_detect", json!({"image":image}));
        assert_eq!(detected, cli(&fixture, &["detect", &image]));
        assert!(!detected["candidates"].as_array().unwrap().is_empty());

        let expected = cli(&fixture, &[mode, &image, "--scene", "scene.json"]);
        let inline = client.report(
            "projection_measure",
            json!({"image":image,"mode":mode,"scene":scene}),
        );
        assert_eq!(inline, expected);
        let file = client.report(
            "projection_measure",
            json!({"image":fixture.root.join(&image),"mode":mode,"scene_file":"scene.json"}),
        );
        assert_eq!(file, expected);
        let status = if mode == "surface" {
            "measured"
        } else {
            "consistent"
        };
        assert_eq!(expected["status"], status, "{expected}");
    }

    let scene = isometric(&fixture);
    fixture.write("scene.json", scene.to_string());
    let tuned = client.report(
        "projection_measure",
        json!({"image":"isometric.png","mode":"isometric","scene":scene,
               "tolerance":5,"boundary_px":2,"refine":true}),
    );
    let expected = cli(
        &fixture,
        &[
            "isometric",
            "isometric.png",
            "--scene",
            "scene.json",
            "--tolerance",
            "5",
            "--boundary-px",
            "2",
            "--refine",
        ],
    );
    assert_eq!(tuned, expected);
    assert!(tuned["area"]["hidden_fraction_range"].is_array());
    client.close();
}

#[test]
fn coordinates_follow_exif_display_orientation() {
    let fixture = Fixture::new("orientation");
    let mut stored = canvas(128, 64, 255.);
    imgproc::rectangle(
        &mut stored,
        Rect::new(8, 8, 40, 16),
        Scalar::all(0.),
        imgproc::FILLED,
        imgproc::LINE_8,
        0,
    )
    .unwrap();
    // APP1 holding one little-endian TIFF tag: orientation 6 (rotate 90 degrees clockwise).
    let exif: &[u8] = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\
        \x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut jpeg = encode(".jpg", &stored);
    jpeg.splice(2..2, exif.iter().copied());
    fixture.write("rotated.jpg", jpeg);

    let mut client = Client::initialized(&fixture.root);
    let report = client.report("projection_detect", json!({"image":"rotated.jpg"}));
    assert_eq!(report["size"], json!([64, 128]));
    let candidates = report["candidates"].as_array().unwrap();
    assert!(!candidates.is_empty());
    for edge in candidates {
        for end in 0..2 {
            let x = edge[end][0].as_f64().unwrap();
            let y = edge[end][1].as_f64().unwrap();
            assert!(
                (36.0..=59.).contains(&x) && (4.0..=52.).contains(&y),
                "{edge}"
            );
        }
    }
    client.close();
}

#[test]
fn rejects_unsafe_ambiguous_and_oversized_input() {
    let fixture = Fixture::new("rejects");
    let scene = perspective(&fixture);
    let image = fs::read(fixture.root.join("perspective.png")).unwrap();
    fs::write(fixture.base.join("outside.png"), &image).unwrap();
    fs::write(fixture.base.join("outside.json"), scene.to_string()).unwrap();
    fixture.write("broken.png", "not an image");
    fixture.write("duplicate.json", r#"{"families":[],"families":[]}"#);
    fixture.write("typo.json", r#"{"occluder":[]}"#);
    fixture.write("large.json", " ".repeat((256 << 10) + 1));
    let mut client = Client::initialized(&fixture.root);

    let measure = |extra: Value| {
        let mut arguments = json!({"image":"perspective.png","mode":"perspective"});
        for (key, value) in extra.as_object().unwrap() {
            arguments[key] = value.clone();
        }
        arguments
    };
    let outside = fixture.base.join("outside.png");
    let mut cases = vec![
        (measure(json!({})), "exactly one"),
        (
            measure(json!({"scene":scene,"scene_file":"typo.json"})),
            "exactly one",
        ),
        (measure(json!({"scene":scene,"extra":1})), "unknown field"),
        (measure(json!({"scene":{"occluder":[]}})), "`occluder`"),
        (
            measure(json!({"scene":{"families":[{"name":"a","edges":[],"kinds":1}]}})),
            "`kinds`",
        ),
        (
            measure(json!({"scene":{"families":[
                {"name":"a","edges":[],"reference":{"edge":0,"length":1,"unit":"m"}}]}})),
            "`unit`",
        ),
        (
            measure(json!({"scene":{"families":[["a",null,[],null]]}})),
            "must be objects",
        ),
        (
            measure(json!({"scene":{"occluders":vec![vec![[1,1]; 128]; 17]}})),
            "numbers",
        ),
        (
            measure(json!({"scene":{"silhouette":vec![[1,1]; 257]}})),
            "at most 256",
        ),
        (
            measure(json!({"scene":{"surface_bands":vec![json!({}); 17]}})),
            "at most 16",
        ),
        (measure(json!({"scene_file":"typo.json"})), "`occluder`"),
        (measure(json!({"scene_file":"duplicate.json"})), "duplicate"),
        (measure(json!({"scene_file":"large.json"})), "exceeds"),
        (measure(json!({"scene_file":"../outside.json"})), "outside"),
        (measure(json!({"scene_file":"missing.json"})), "resolved"),
        (measure(json!({"scene":scene,"tolerance":30})), "tolerance"),
        (
            measure(json!({"scene":scene,"boundary_px":33})),
            "boundary_px",
        ),
        (
            measure(json!({"scene":scene,"image":"../outside.png"})),
            "outside",
        ),
        (measure(json!({"scene":scene,"image":outside})), "outside"),
        (measure(json!({"scene":scene,"image":"."})), "regular file"),
        (
            measure(json!({"scene":scene,"image":"broken.png"})),
            "decode",
        ),
        (
            measure(json!({"scene":scene,"mode":"detect"})),
            "unknown variant",
        ),
        (
            measure(json!({"scene":scene,"mode":"surface"})),
            "surface bands only",
        ),
        (
            measure(json!({"scene":{"families":[
                {"name":"a","kind":"finite","edges":[[[0,0],[900,0]]]}]}})),
            "invalid endpoint",
        ),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside, fixture.root.join("link.png")).unwrap();
        symlink(
            fixture.base.join("outside.json"),
            fixture.root.join("link.json"),
        )
        .unwrap();
        cases.push((
            measure(json!({"scene":scene,"image":"link.png"})),
            "outside",
        ));
        cases.push((measure(json!({"scene_file":"link.json"})), "outside"));
    }
    for (arguments, expected) in cases {
        let message = client.error("projection_measure", arguments.clone());
        assert!(message.contains(expected), "{arguments}: {message}");
    }
    let message = client.error(
        "projection_detect",
        json!({"image":"perspective.png","refine":true}),
    );
    assert!(message.contains("unknown field"), "{message}");
    let unknown = client.request("tools/call", json!({"name":"projection_other"}));
    assert_eq!(unknown["error"]["code"], -32602);

    // Failures leave the session usable.
    client.report("projection_measure", measure(json!({"scene":scene})));
    client.close();
}

#[test]
fn rejects_large_headers_before_allocating_a_raster() {
    let fixture = Fixture::new("pixel-budget");
    perspective(&fixture);
    // A 6400 by 6400 grayscale PNG with a valid IHDR and no pixel data.
    fixture.write("header.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x19\0\0\0\x19\0\x08\0\0\0\0\x39\x1d\0\x9d\0\0\0\0IDAT\x35\xaf\x06\x1e\0\0\0\0IEND\xae\x42\x60\x82");
    fixture.write("header.pgm", b"P5\n6400 6400\n255\n");
    let mut jpeg = encode(".jpg", &canvas(8, 8, 0.));
    let frame = jpeg.windows(2).position(|m| m == [0xff, 0xc0]).unwrap();
    jpeg[frame + 5..frame + 9].copy_from_slice(&[0x19, 0, 0x19, 0]);
    fixture.write("header.jpg", jpeg);

    // A client environment cannot replace the session's fixed native limit.
    let mut client = Client::spawn_with_pixel_limit(&fixture.root, Some("4"));
    client.initialize();
    let report = client.report("projection_detect", json!({"image":"perspective.png"}));
    assert_eq!(report["size"], json!([200, 160]));
    for image in ["header.png", "header.pgm", "header.jpg"] {
        let message = client.error("projection_detect", json!({"image":image}));
        assert!(message.contains("40000000 pixels"), "{image}: {message}");
    }
    client.close();
}

#[cfg(unix)]
#[test]
fn follows_an_authorized_link_to_a_regular_file() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new("in-root-link");
    perspective(&fixture);
    symlink("perspective.png", fixture.root.join("in-root.png")).unwrap();
    let mut client = Client::initialized(&fixture.root);
    let linked = client.report("projection_detect", json!({"image":"in-root.png"}));
    let direct = client.report("projection_detect", json!({"image":"perspective.png"}));
    assert_eq!(linked, direct);
    client.close();
}

#[test]
fn bounds_result_size() {
    let fixture = Fixture::new("result");
    let mut image = canvas(3200, 3200, 255.);
    for y in (8..3180).step_by(24) {
        for x in (8..3180).step_by(24) {
            imgproc::rectangle(
                &mut image,
                Rect::new(x, y, 14, 14),
                Scalar::all(0.),
                imgproc::FILLED,
                imgproc::LINE_8,
                0,
            )
            .unwrap();
        }
    }
    fixture.image("dense.png", &image);
    let mut client = Client::initialized(&fixture.root);
    let message = client.error("projection_detect", json!({"image":"dense.png"}));
    assert!(message.contains("Result exceeds"), "{message}");
    client.close();
}

#[test]
fn serves_discovery_clients() {
    let fixture = Fixture::new("discovery");
    perspective(&fixture);
    let mut client = Client::spawn(&fixture.root);
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientInfo":{"name":"test","version":"1"},
        "io.modelcontextprotocol/clientCapabilities":{}
    });
    let discovered = client.request("server/discover", json!({"_meta":meta}));
    let versions = discovered["result"]["supportedVersions"]
        .as_array()
        .unwrap_or_else(|| panic!("{discovered}"));
    assert!(versions.contains(&json!("2026-07-28")), "{discovered}");
    let called = client.request(
        "tools/call",
        json!({"_meta":meta,"name":"projection_detect",
               "arguments":{"image":"perspective.png"}}),
    );
    assert_eq!(
        called["result"]["structuredContent"]["size"],
        json!([200, 160]),
        "{called}"
    );
    client.close();
}

#[test]
fn closing_input_with_a_call_in_flight_exits_cleanly() {
    let fixture = Fixture::new("drain");
    surface(&fixture);
    let mut client = Client::initialized(&fixture.root);
    client.send(json!({"jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"projection_detect","arguments":{"image":"surface.png"}}}));
    client.input.take();
    let mut line = String::new();
    client.output.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        reply["result"]["structuredContent"]["size"],
        json!([280, 200])
    );
    assert!(client.child.wait().unwrap().success());
}

#[test]
fn stops_on_oversized_message_and_unsuitable_root() {
    let fixture = Fixture::new("limits");
    let mut client = Client::initialized(&fixture.root);
    // The server may close the pipe before accepting the whole line.
    let _ = client
        .input
        .as_mut()
        .unwrap()
        .write_all(&vec![b' '; 2 << 20]);
    let mut line = String::new();
    assert_eq!(client.output.read_line(&mut line).unwrap(), 0, "{line}");
    client.child.wait().unwrap();

    fixture.write("file", "");
    for root in [
        PathBuf::from("relative"),
        PathBuf::from("/"),
        fixture.root.join("file"),
        fixture.root.join("missing"),
    ] {
        let output = Command::new(BINARY)
            .args(["mcp", "--root"])
            .arg(&root)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{root:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("--root"));
    }
}
