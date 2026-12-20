# ADR-0001: ScoutBot Autonomous Navigation & Mapping Architecture

- **Status:** Proposed (pending open decisions in Section 7)
- **Date:** 2026-12-14
- **Context:** ScoutBot (Raspberry Pi + Arduino motor controller, RPLIDAR, RGB camera, custom Rust `axum`/`tokio` server)

---

## 1. Context & Problem Statement

ScoutBot is an indoor driving robot equipped with a Raspberry Pi, an Arduino motor controller (`f`, `b`, `l`, `r`, `x`, `y`, `s` serial commands), a 2D spinning **RPLIDAR**, and an **RGB camera**, with **no wheel encoders and no IMU**.

We want ScoutBot to:
1. Reliably detect and avoid obstructions (including dynamic obstacles such as moved furniture or people).
2. Continuously map rooms and record objects with their positions on a floor plan.
3. Know its current position and room, and navigate autonomously to high-level goals (e.g., *"go to kitchen"*).

---

## 2. Architecture Decisions

### D1. Sensor Division of Responsibilities (LIDAR + RGB Only)
- **RPLIDAR (primary metric sensor):** Handles obstacle distance checks, 2D occupancy grid mapping, scan-matched pose estimation, and live dynamic obstacle overlay.
- **RGB Camera (semantic & blind-spot sensor):** Handles object/room recognition, semantic labeling, and optionally detects 2D LIDAR blind spots (overhanging tabletops, low obstacles, drop-offs, glass/dark surfaces).
- **Safety fusion rule:** Take the conservative union—halt if *either* LIDAR detects an intrusion in the stop corridor or RGB flags an obstruction/drop-off.

### D2. Software Stack: Custom Rust Over ROS 2 (for v1)
- **Decision:** Keep the stack in **custom Rust** inside `axum_server` (`tokio` async tasks) rather than migrating to ROS 2.
- **Rationale:**
  - Single-binary deployment on Raspberry Pi with no Ubuntu version pinning, `colcon`, or DDS/QoS overhead.
  - Obstacle avoidance, 2D occupancy grids, correlative scan matching, and A\* pathfinding are compact and fast in Rust (`< 5 ms` A\* on a `400×400` grid).
  - AI/VLM integration is simpler via native HTTP/ONNX (`reqwest` / `ort`) than ROS bridges.
- **Escape hatch:** If whole-house multi-room drift later requires pose-graph loop closure, a containerized ROS 2 `slam_toolbox` node can be bridged solely for `/scan` and `/map` without rewriting the Rust control/AI stack.

### D3. Collision Avoidance (Local Hard-Stop Guard)
- **Decision:** Run a dedicated, on-Pi `safety_guard` task at full LIDAR scan rate (`5–10 Hz`) with zero network dependency.
- **Behavior:**
  - Converts polar scans `(r, θ)` to robot-frame `(x, y)` and checks a forward corridor box (`0 < x < d_stop`, `|y| < robot_width / 2 + margin`).
  - Filters single-ray noise by requiring `≥ 3` adjacent rays in the stop zone.
  - Immediately cancels active movement, sends `s` to the Arduino, and blocks forward (`f`) commands while obstructed.

### D4. 2D SLAM & Coordinate System (No Wheel Encoders / IMU)
- **Decision:** Use a single **2D map coordinate frame** anchored at `(0, 0, 0°)` where the mapping run begins, stored as a **2D log-odds occupancy grid** (e.g., `5 cm` resolution, `400×400` cells = `20 m × 20 m`).
- **Pose estimation:** Estimate `(x, y, θ)` via **correlative scan matching** (coarse-to-fine search over `(Δx, Δy, Δθ)` against the occupancy grid) rather than vanilla ICP, for better robustness without wheel odometry. Update grid cells via Bresenham raycasting.
- **Mapping workflow (v1):** Use an initial **manual mapping run** (driving ScoutBot via the web controller) to build and persist the static map + semantic map to disk before autonomous navigation. Online map updates and frontier exploration are deferred to a later phase.

### D5. Semantic Mapping (RGB + LIDAR Fusion)
- **Decision:** Run an asynchronous `semantic_task` at `1–2 Hz` (or every `~0.3 m` traveled) that pairs `(RGB frame, SLAM pose, LaserScan)`.
- **Projection pipeline:**
  1. Detect objects in RGB `(label, bbox)`.
  2. Convert the bounding box's horizontal pixel span `[u_min, u_max]` to bearing angles `[α_min, α_max]` using camera horizontal FOV / intrinsics and fixed camera-to-LIDAR extrinsic offset.
  3. Sample LIDAR rays inside `[α_min, α_max]` and take the nearest tight cluster's range (avoiding background wall bleed-through).
  4. Transform `(range, bearing)` from robot frame to map `(X_obj, Y_obj)` using the current SLAM pose `(x, y, θ)`.
  5. Upsert/deduplicate detections within a merge radius (`~0.5 m`) into a persistent JSON semantic map (`{ rooms, objects }`).

### D6. Navigation & Dynamic Obstacle Handling (Two-Layer Map + A\* Replanning)
- **Decision:** Adopt **Two-Layer Costmap + Fast A\* Replanning** (Option A).
- **Map layers:**
  - **Static layer:** Persisted occupancy grid from the mapping run.
  - **Live obstacle layer:** Short-TTL (`1–2 s`) grid stamped from live RPLIDAR scans and cleared along free rays.
  - **Combined planning grid:** `occupied = static || live`, inflated by `robot_radius + safety_margin`.
- **Planning & following loop (`5–10 Hz`):**
  1. Resolve target room/object from the semantic JSON map to a free-space goal cell.
  2. Run **A\*** (`pathfinding` crate) on the combined inflated grid with line-of-sight waypoint smoothing.
  3. Follow waypoints with **Pure Pursuit** (`0.3–0.5 m` lookahead), translating heading error `Δθ` into discrete Arduino commands (`f`, `l`, `r`, `s`).
  4. **Dynamic replanning:** Whenever any cell within `~1.5 m` lookahead along the active path becomes occupied in the live layer, re-run A\* (with `250–500 ms` cooldown and hysteresis) so ScoutBot smoothly routes around moved obstacles (e.g., a chair) and rejoins the corridor.
  5. **Blocked recovery:** If A\* returns no path, stop, wait `2–3 s`, let stale live cells decay, re-scan, and either back up (`b`) or report `"path blocked"`.

---

## 3. Target System Architecture (Rust / Tokio)

```
┌──────────────┐   watch<LaserScan>   ┌──────────────────┐
│  lidar_task  ├─────────────────────►│   safety_guard   ├──► hard stop ("s")
│ (rplidar_drv)│         │            └──────────────────┘
└──────────────┘         │            ┌──────────────────┐
                         ├───────────►│    slam_task     ├──► watch<Pose, Grid>
                         │            │ (correlative SM) │         │
┌──────────────┐         ▼            └──────────────────┘         │
│  camera_task ├──► semantic_task ◄────────────────────────────────┤
│ (v4l/nokhwa) │    (RGB+LIDAR → semantic_map.json)                │
└──────────────┘                                                   ▼
                                      ┌──────────────────┐  ┌─────────────┐
                                      │  nav_task (A* +  │  │  axum / ws  │
                                      │  Pure Pursuit)   │  │  Web UI     │
                                      └────────┬─────────┘  └─────────────┘
                                               ▼
                                      Arduino Motor Driver
```

### Planned Core Crates
- `rplidar_drv` + `serialport` — RPLIDAR scan ingestion (and direct Arduino serial if `server.py` is retired)
- `nalgebra` — 2D poses (`Isometry2`) and coordinate transforms
- `pathfinding` — A\* planning on the inflated occupancy grid
- `v4l` or `nokhwa` — RGB camera capture
- `axum` (with `ws` feature) + `tokio` — HTTP API, WebSocket telemetry, and UI hosting
- `serde` / `serde_json` — semantic map and configuration persistence

---

## 4. Consequences

### Positive
- Fast, deterministic, single-binary Rust runtime on Raspberry Pi with low memory footprint.
- Hard safety stop is strictly local and decoupled from AI/network latency.
- Clean separation between static map and live obstacles prevents temporary clutter from corrupting the saved floor plan.

### Trade-offs & Risks
- **No encoders/IMU:** Pure LIDAR scan matching can slip during fast in-place rotations or long featureless corridors. Mitigated by capping turn speeds, running at full scan rate, and reserving ROS 2 `slam_toolbox` as a drop-in fallback.
- **2D LIDAR height limitation:** Obstacles above/below the scan plane require RGB depth/segmentation to guarantee full collision safety.
- **Discrete motor commands:** Coarse `f/l/r/s` pulses produce choppier path tracking than continuous velocity control (`v, ω`); Pure Pursuit deadband tuning will be needed.

---

## 5. Frontend Decision (Pending Confirmation)

- The current `axum_server/index.html` is **not sufficient as-is** (hardcoded IP `192.168.1.35:3000`, touch-only handlers, no WebSocket or map canvas).
- **Recommended:** Upgrade `index.html` to a **WebSocket + HTML5 `<canvas>`** dashboard (works on phone + desktop, zero install, native MJPEG support, draws occupancy grid + LIDAR + A\* path + semantic labels).
- **Alternative (`egui`):** Useful later as a dedicated native desktop debugging/tuning app (live parameter sliders, telemetry plots, shared Rust types), but unnecessary overhead for primary robot control and mobile driving.

---

## 6. Phased Implementation Plan

1. **Phase 1 — Perception & Safety:** `lidar_task` + `safety_guard` + WebSocket live scan viewer in UI.
2. **Phase 2 — 2D SLAM & Mapping:** `slam_task` (correlative scan matching + occupancy grid + save/load map).
3. **Phase 3 — Semantic Mapping:** `camera_task` + `semantic_task` (camera-to-LIDAR calibration + object/room JSON map).
4. **Phase 4 — Autonomous Navigation:** Two-layer costmap + A\* replanning + Pure Pursuit + natural-language goal routing.

---

## 7. Open Decisions Needed

1. **Frontend:** Upgraded Axum Web/Canvas UI only, or also a native desktop `egui` debugger?
2. **Vision / AI compute:** On-device Raspberry Pi (`ort` + YOLO), offloaded to a local PC/Mac, or cloud VLM API? (And which Pi model?)
3. **Arduino transport:** Keep `Rust → UDP → server.py → Serial`, or connect Rust directly to `/dev/ttyACM0` and retire `server.py`?
4. **Hardware specifics:** Exact RPLIDAR model (A1/A2/C1/etc.), robot footprint (`width × length`), and camera FOV / mount offset relative to LIDAR.
5. **Room labeling & boot relocalization:** Manual click-to-label rooms on the UI, automatic VLM labeling, or hybrid? On boot, can v1 assume starting at the known home pose `(0, 0, 0°)`?
