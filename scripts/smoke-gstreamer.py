import json
import os
from pathlib import Path

import gi

gi.require_version('Gst', '1.0')
from gi.repository import Gst

runtime = Path(os.environ['ATIMAGE_SMOKE_RUNTIME']).resolve()
output = Path(os.environ['ATIMAGE_SMOKE_OUTPUT'])
policy = json.loads((runtime / 'manifest.json').read_text())['gstreamer']
Gst.init(None)
if Gst.version()[:2] != (1, 24):
    raise RuntimeError('Pinned GStreamer 1.24.x is required')
for name in policy['elements']:
    factory = Gst.ElementFactory.find(name)
    if factory is None:
        raise RuntimeError(f'Packaged GStreamer element is unavailable: {name}')
    plugin = Path(factory.get_plugin().get_filename()).resolve()
    if plugin.parent != runtime / 'gstreamer/plugins' or plugin.name not in policy['plugins']:
        raise RuntimeError(f'GStreamer element escaped the packaged runtime: {name}')

pipeline = Gst.parse_launch('appsrc name=source format=time ! videoconvert ! videocrop ! videoscale ! queue ! vp8enc deadline=1 ! webmmux ! filesink name=sink')
source = pipeline.get_by_name('source')
source.set_property('caps', Gst.Caps.from_string('video/x-raw,format=RGB,width=64,height=64,framerate=1/1'))
pipeline.get_by_name('sink').set_property('location', str(output))
try:
    if pipeline.set_state(Gst.State.PLAYING) == Gst.StateChangeReturn.FAILURE:
        raise RuntimeError('GStreamer pipeline could not start')
    for index in range(3):
        buffer = Gst.Buffer.new_wrapped(bytes([index * 80]) * (64 * 64 * 3))
        buffer.pts = index * Gst.SECOND
        buffer.duration = Gst.SECOND
        if source.emit('push-buffer', buffer) != Gst.FlowReturn.OK:
            raise RuntimeError('GStreamer appsrc could not accept a frame')
    source.emit('end-of-stream')
    message = pipeline.get_bus().timed_pop_filtered(30 * Gst.SECOND, Gst.MessageType.ERROR | Gst.MessageType.EOS)
    if message is None:
        raise RuntimeError('GStreamer pipeline timed out')
    if message.type == Gst.MessageType.ERROR:
        raise RuntimeError(str(message.parse_error()))
finally:
    pipeline.set_state(Gst.State.NULL)
if not output.is_file() or output.read_bytes()[:4] != bytes.fromhex('1a45dfa3'):
    raise RuntimeError('GStreamer pipeline did not produce WebM bytes')
print('Pinned GStreamer pipeline smoke passed')
