# Linux PipeWire audio capture
- **Linux desktop audio with large PipeWire buffer sizes.** Linux audio capture now sizes its backlog threshold from the observed PipeWire graph quantum plus one packet residual, stopping healthy 2048-frame desktop cycles from being trimmed while still dropping audio after real stalls.
