This repository contains some code to my driving robot. Robot has a camera attached wired to raspberry pi and arduino is used to controlling the motors. 
I want to add some capability for autonomous driving that is powerd by AI model. 
I would like to be able to provide model a house plan with descriptions of each room/space, robot should be able based on video feed to idenfiy rough position where it is in the room and given a prompt "go to kitchen" figure out how to get to the kitchen.

## Incorporating Slamtec RPLIDAR & ESP32

We also have a **Slamtec RPLIDAR** and **ESP32 boards** available, which solve the hardest parts of indoor autonomous driving while letting the AI model focus on high-level reasoning:

- **Slamtec RPLIDAR (360° 2D laser scanner):**
  - **2D Mapping & Precise Localization:** Builds a metric occupancy map of the house (walls, doorways, furniture) and continuously tracks the robot's exact position and heading via scan matching / AMCL—turning a rough visual room guess into centimeter-level localization.
  - **Real-Time Obstacle Avoidance:** Detects chair legs, boxes, and walls at 360° in real time so the robot never bumps into obstacles while navigating doorways and hallways.
  - **Odometry without Wheel Encoders:** LIDAR scan matching can estimate motion between scans directly, giving reliable movement feedback even before adding wheel encoders or an IMU.
- **Pi Camera + AI Model (Semantic Layer):**
  - Maps natural-language prompts (e.g., `"go to kitchen"`) to labeled rooms on the house plan.
  - Uses the live video feed to confirm room identity against semantic descriptions and answer visual queries (e.g., *"what do you see?"*).
- **ESP32 Boards (Optional Low-Latency Controller / Safety Bridge):**
  - Can act as a dedicated real-time motor & safety watchdog (automatically stopping motors if command TTL expires or a bumper triggers), or replace/augment the Arduino with built-in Wi-Fi, hardware PWM, and extra GPIO for future encoders/IMU/bumpers.

## Proposed Room Mapping Process & Operator UI

- **Encoder-less Room Mapping:**
  1. Drive Scoutbot slowly (`0.05–0.10 m/s`, gentle turns) around the floor once while the RPLIDAR scans at ~10 Hz.
  2. Use laser scan matching (`rf2o_laser_odometry` with `sllidar_ros2`) to estimate `(Δx, Δy, Δθ)` motion from overlapping walls/corners without wheel encoders.
  3. Build the 2D occupancy grid with `slam_toolbox` (handling loop closure) and export `floor.pgm` + `floor.yaml` (or use `BreezySLAM` for a quick Raspberry Pi bench test).
  4. Tag room zones and semantic descriptions on top of the saved map.
- **Operator Web UI (Map + Approximate Robot Position):**
  - Extend `axum_server/index.html` to display the saved floor map alongside the live camera feed and teleop controls.
  - Stream live `AMCL /odom` pose estimates over WebSocket/SSE from Axum to render the robot's approximate position, heading, and uncertainty halo on the map in real time.
