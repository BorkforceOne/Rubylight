## desktop
- **Video → Native decoders** now defaults to **Automatic**. On Linux, Nightjar can reduce decoding delay by using its own VA-API decoder for unpacked 8-bit 4:2:0 video. Testing your GPU with short clips can slow the first launch. If the check fails, Nightjar uses FFmpeg and shows a notice.
- Windows keeps using FFmpeg in **Automatic** because native decoding delivered more late pictures in some tests. Choose **On** to try native decoders without the check or **Off** to keep FFmpeg. The performance overlay shows which decoder is active.
