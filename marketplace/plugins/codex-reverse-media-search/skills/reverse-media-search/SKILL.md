---
name: reverse-media-search
description: Find public web sources for pictures, animated WebP, GIF or video clips. Inspect the timeline, ask how finely to sample it, and verify candidate pages or X-hosted videos using matching frames and timestamps.
metadata:
  short-description: Trace images and clips to matching web media and posts
  version: "0.3.0"
  author: "gaze9999"
  repository: "https://github.com/gaze9999/codex-toolkit"
---

# Reverse media search

## Inspect and choose frames

Use the bundled [Rust CLI](cli/Cargo.toml). Run it from this Skill directory with `cargo run --locked --manifest-path cli/Cargo.toml --target-dir <writable-build-cache> -- MEDIA --inspect`. Use an existing compatible build when available. Images (PNG, JPEG, GIF, WebP) use native Rust decoding. Video needs ffprobe and ffmpeg on PATH. Inspect returns JSON dimensions, total frame count and duration in seconds without extracting files.

For a still image, use its single frame. For animation or video, honor the user's selected timestamps, count, interval or full sequence. When unspecified, ask in chat using the actual duration and frame count. Offer a quick three-frame sample, a finer interval with an estimated sample count, or every frame for short clips. Mention the number of distinct frames available when the requested interval is finer than the media. Local extraction and provider submissions can have different limits.

Replace `--inspect` with one sampling option:

| Option | Selection |
|---|---|
| `--count 6` | Up to six evenly spaced frame indices starting at frame zero |
| `--interval 0.1` | Frames displayed at multiples of 100 ms |
| `--at 0.03 0.27 1.35` | Frames displayed at those playback offsets |
| `--all-frames` | Every frame, including identical or zero-duration frames |

The JSON lists zero-based indices, actual frame start times and PNG paths. Each invocation creates a private output folder. Use `--output-parent` to select a browser-readable workspace directory if necessary. For timed selections, several times on the same frame produce one PNG. Treat repeated images as a single search lead.

## Find and verify a source

- For an X-style public media basename, check `https://video.twimg.com/tweet_video/{basename}.mp4` first. Compare dimensions, timing and decoded imagery across the clip. A positive response alone does not establish a match. A direct MP4 identifies the media, not the author or posting account.
- For X/Twitter post discovery, search public indexes for the exact basename, URL and relevant clues. The keyless [FxTwitter API](https://api.fxtwitter.com/2/openapi.json) exposes `GET /2/search?q=...&feed=latest` and `GET /2/status/{id}`. Search may be unavailable. Verify candidate status IDs against the returned post media and credits. Never substitute a media ID for a post ID.
- For visual search, send only the authorized frames to the authorized provider. In [Google Lens](https://support.google.com/websearch/answer/1325808), upload one frame per query. Check exact matches where offered. On a rate limit or human verification challenge, pause provider requests and continue independent source checks.
- Open candidate pages and compare imagery, motion, attribution, linked originals and dates. Return the strongest verified links, indicating direct media, credited original and repost as appropriate. Distinguish service failures from empty results. Remove temporary query frames after use unless needed for the requested delivery.
