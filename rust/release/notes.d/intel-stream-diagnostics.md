## en
- **Blurry AV1 video on Intel graphics.** The encoder could leave more than half of the bitrate unused while a video played. AV1 now gets the larger bitrate buffer that H.264 already had (#454).
- Streams from Intel graphics no longer carry the padding the encoder adds to keep its bitrate constant. That could be more than half of what was sent, so there is more room on Wi-Fi.
- **HEVC from Intel graphics that never shows a picture.** If a device asks for one keyframe after another at the start, the host now opens the encoder again in a simpler way within a few seconds, without the older pictures it keeps for repairs. If HEVC still shows nothing, please send a new support bundle (#454).
- Support bundles now show what Quick Sync put in the first HEVC picture and how much of the AV1 bitrate went to picture detail.
