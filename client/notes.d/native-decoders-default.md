## desktop
- On Linux and Windows, **Native decoders** now defaults to **Automatic**. Nightjar checks your GPU with short video clips before using its own hardware decoder. This can reduce decoding delay, though some frames can take longer. The first stream can take a little longer to start.
- If the check fails, Nightjar uses FFmpeg and shows a notice. The performance overlay names the active decoder. The first natively decoded stream offers **Turn off** in the Control Center. Under **Video**, choose **Off** to keep FFmpeg or **On** to skip the check.
