# Linux bitrate changes
- **Smoother bitrate changes on Linux.** The Linux packages now change the bitrate of a running VA-API stream in place. Until now each change started the encoder over and sent a full keyframe, a burst of data just when the network had become tight. Small changes, which were skipped to save that keyframe, now apply too.
