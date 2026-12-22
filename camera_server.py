# Web streaming example
# Source code from the official PiCamera package
# http://picamera.readthedocs.io/en/latest/recipes2.html#web-streaming

import io
import os
import picamera2
from picamera2.outputs import FileOutput
import logging
import socketserver
from threading import Condition
from http import server
from libcamera import Transform

PAGE="""\
<html>
<head>
<title>Raspberry Pi - Surveillance Camera</title>
</head>
<body>
<center><h1>Raspberry Pi - Surveillance Camera</h1></center>
<center><img src="stream.mjpg" style="max-width: 100%; height: auto;"></center>
</body>
</html>
"""

class StreamingOutput(object):
    def __init__(self):
        self.frame = None
        self.buffer = io.BytesIO()
        self.condition = Condition()

    def write(self, buf):
        if buf.startswith(b'\xff\xd8'):
            # New frame, copy the existing buffer's content and notify all
            # clients it's available
            self.buffer.truncate()
            with self.condition:
                self.frame = self.buffer.getvalue()
                self.condition.notify_all()
            self.buffer.seek(0)
        return self.buffer.write(buf)
        
class StreamingOutputBuffered(io.BufferedIOBase):
    def __init__(self):
        self.frame = None
        self.condition = Condition()
        
    def write(self, buf):
        with self.condition:
            self.frame = buf
            self.condition.notify_all()

class StreamingHandler(server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == '/':
            self.send_response(301)
            self.send_header('Location', '/index.html')
            self.end_headers()
        elif self.path == '/index.html':
            content = PAGE.encode('utf-8')
            self.send_response(200)
            self.send_header('Content-Type', 'text/html')
            self.send_header('Content-Length', len(content))
            self.end_headers()
            self.wfile.write(content)
        elif self.path == '/stream.mjpg':
            self.send_response(200)
            self.send_header('Age', 0)
            self.send_header('Cache-Control', 'no-cache, private')
            self.send_header('Pragma', 'no-cache')
            self.send_header('Content-Type', 'multipart/x-mixed-replace; boundary=FRAME')
            self.end_headers()
            try:
                while True:
                    with output.condition:
                        output.condition.wait()
                        frame = output.frame
                    self.wfile.write(b'--FRAME\r\n')
                    self.send_header('Content-Type', 'image/jpeg')
                    self.send_header('Content-Length', len(frame))
                    self.end_headers()
                    self.wfile.write(frame)
                    self.wfile.write(b'\r\n')
            except Exception as e:
                logging.warning(
                    'Removed streaming client %s: %s',
                    self.client_address, str(e))
        else:
            self.send_error(404)
            self.end_headers()

class StreamingServer(socketserver.ThreadingMixIn, server.HTTPServer):
    allow_reuse_address = True
    daemon_threads = True

def select_full_fov_mode(camera):
    """Pick the fastest sensor mode covering the full active sensor area."""
    modes = getattr(camera, "sensor_modes", None) or []
    if not modes:
        return None
    return max(
        modes,
        key=lambda m: (
            m["crop_limits"][2] * m["crop_limits"][3],
            m.get("fps", 0),
        ),
    )


def compute_main_size(sensor_size, target_width=640):
    """Scale sensor_size to target_width while preserving native aspect ratio (even dims)."""
    sensor_w, sensor_h = sensor_size
    width = min(target_width, sensor_w)
    width = max(2, (width // 2) * 2)
    height = max(2, int(round(width * sensor_h / sensor_w / 2)) * 2)
    return (width, height)


def create_full_fov_video_config(camera, target_width=640, transform=None):
    mode = select_full_fov_mode(camera)
    kwargs = {}
    if transform is not None:
        kwargs["transform"] = transform

    if mode is None:
        main_size = compute_main_size(camera.sensor_resolution, target_width)
        return camera.create_video_configuration(main={"size": main_size}, **kwargs), None

    main_size = compute_main_size(mode["size"], target_width)
    try:
        config = camera.create_video_configuration(
            main={"size": main_size},
            sensor={"output_size": mode["size"]},
            **kwargs,
        )
    except TypeError:
        # Fallback for older picamera2 versions without the `sensor` kwarg
        config = camera.create_video_configuration(
            main={"size": main_size},
            raw={"size": mode["size"]},
            **kwargs,
        )
    return config, mode


logging.basicConfig(level=logging.INFO)

# Mounted upside down by default; set CAMERA_FLIP_180=0 to disable 180° flip.
flip_180 = os.environ.get("CAMERA_FLIP_180", "1").lower() in ("1", "true", "yes")
camera_transform = Transform(hflip=1, vflip=1) if flip_180 else Transform()

with picamera2.Picamera2() as camera:
    config, selected_mode = create_full_fov_video_config(
        camera,
        target_width=640,
        transform=camera_transform,
    )
    camera.configure(config)
    logging.info(
        "Camera configured: sensor_resolution=%s selected_mode=%s main=%s flip_180=%s",
        camera.sensor_resolution,
        selected_mode["size"] if selected_mode else None,
        config["main"]["size"],
        flip_180,
    )

    encoder = picamera2.encoders.MJPEGEncoder(bitrate=10000000)
    output = StreamingOutputBuffered()
    camera.start_recording(encoder, FileOutput(output))
    try:
        address = ('0.0.0.0', 8000)
        server = StreamingServer(address, StreamingHandler)
        server.serve_forever()
    finally:
        camera.stop_recording()
