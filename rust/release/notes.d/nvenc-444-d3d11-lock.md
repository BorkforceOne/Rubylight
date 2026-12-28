# Safer NVIDIA 10-bit 4:4:4 handoff
- **10-bit 4:4:4 streams.** While the NVIDIA driver prepares a 10-bit 4:4:4 picture for the encoder, the host now holds the graphics context's lock. This guards against a possible graphics-context fault from the handoff; no fault has been reported in Rubylight, and the stream is otherwise unchanged.
