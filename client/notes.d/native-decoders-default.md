## desktop
- **Native decoders** are now the default on Linux and Windows. **Automatic** checks your graphics card once with short clips against known checksums and uses Nightjar's own VA-API, Vulkan Video or D3D12VA decoder where it decodes right; FFmpeg stays as the visible fallback. **On** tries every native decoder and **Off** keeps FFmpeg only.
- When Automatic falls back to FFmpeg for a codec, the performance overlay, log and a notice say so. After an update the first natively decoded stream offers a one-click **Turn off**.
