# NVENC at very high bitrates
- **Bitrates no NVIDIA encoder can do are no longer asked for.** HEVC ends at 800 Mbps and H.264 at 1000 Mbps in the standards themselves. A device could ask for up to 2000 Mbps, the driver refused, and on one PC the graphics device was lost and Rubylight closed. The stream now runs at the highest rate the codec allows, and the console and the log name it.
- **A graphics reset during an NVIDIA stream is handled more carefully.** Rubylight gives a lost device no more work while it closes the encoder and starts again, and the log shows each step.
