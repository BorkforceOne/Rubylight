# HDR for games that ask the graphics card

Elden Ring, Sekiro, Armored Core VI, the Resident Evil 2 and 3 remakes and Atomfall switch HDR on through the graphics card's own interface, NVIDIA's NVAPI or AMD's AGS, instead of Windows. A stream then meets two problems:

1. **The HDR switch in the game is grey.** Those interfaces know the displays connected to the card. A virtual display belongs to another driver, so for the game there is no HDR display.
2. **On a real HDR display the stream looks washed out.** The game hands Windows a 10-bit picture in HDR10 (PQ, BT.2020) without naming its color space. Windows takes it for sRGB and composes it that way, and the capture gets the result.

Rubylight changes nothing inside a game: no injection, no replaced driver library, no bundled or named mod.

## What is possible

| Way | Works? | Why |
| --- | --- | --- |
| Play the game on a real HDR display, or an HDMI or DisplayPort dummy plug that reports HDR, beside the virtual one | **Yes, built** | The card sees the display, so the game does too. The plug must report HDR in its EDID; many cheap ones don't |
| Read the unlabeled picture as HDR10 again | **Yes, built** | Windows' composition can be undone, see below |
| Make NVAPI or AGS report HDR for the virtual display | **No** | `NvAPI_Disp_GetHdrCapabilities` takes a display ID the NVIDIA driver gives out, and `AGSDisplayInfo` lists the displays attached to the Radeon. The virtual display's driver has no say in either; only code inside the game could change the answer |
| Give a free connector an HDR EDID through NVAPI | **No on GeForce** | nvapi.h says `NvAPI_GPU_SetEDID` "will NOT be supported on GeForce, Quadro VX, Tesla". We don't offer it for the workstation cards that have it |
| Give a free connector an HDR EDID through AMD's ADL | **Open** | AMD's own samples emulate a display on a connector (`ADL2_Adapter_ConnectionData_Set`, `ADL2_Adapter_EmulationMode_Set`), if `ADL2_Adapter_EDIDManagement_Caps` says so. Whether a consumer Radeon says so is unknown to us; the read-only question comes first. Not built |
| Custom resolutions | **No** | They add timings to a display the card already knows, not a display and not HDR |
| A replaced EDID in the registry (`EDID_OVERRIDE`) | **Not offered** | It works on a monitor that is connected, and changes that monitor for everything on the PC |
| Leave HDR off in the game and use RTX HDR | **Yes, exists** | An SDR game becomes an HDR stream, on NVIDIA cards with the NVIDIA components |

## The picture

Windows composes a picture without a color space as sRGB, with white at its **SDR content brightness** `W`, into FP16 scRGB: `value = srgb_to_linear(code) * W / 80`. The inverse gives the PQ code back. The worst rounding error of FP16 is 0.19 of a 10-bit code for `W` from 80 to 1000 nits (calculated over all 1024 codes), so no code is lost.

- `Pixel::RgbaF16Pq` labels such a texture: the same texture, no copy. `color.hlsl` turns the values back into codes where it loads a pixel (`composed_codes`), and from there on they go the way of a capture Windows labels HDR10: PQ, HLG, and tone mapping for an SDR stream. The encoder's HDR metadata is the display's, as before. The client sees an ordinary HDR10 stream.
- It needs FP16, which a display with Windows HDR on gives. With Windows HDR off the desktop has 8 bits and the codes are gone, so nothing is relabeled then, whatever format the capture has. `dd_hdr_option` turns Windows HDR on for an HDR stream and back afterwards.
- Only a real display is read this way. The choice is saved for the game, so it also meets a device that asks for a virtual display and a stream that moved on after the HDR monitor was unplugged; the game's picture there is ordinary. While Windows does not say what the display is, nothing is relabeled.
- Only the game's own fullscreen window in front is read this way. The desktop's or a launcher's white would become 10000 nits.

## The choice

`hdr_picture` is `windows` or `hdr10`, for the host or one game. Nothing switches by itself.

The host may suggest it. `hdr_picture::Check` reads 16 rows of 256 pixels about once a second, copied on the GPU and read when done, and only for a game of the list, on a real display on an AMD or NVIDIA card with Windows HDR on. Two facts tell HDR10 codes from an ordinary picture:

- PQ spends its codes on 10000 nits. Paper white is near 0.58 and highlights seldom pass 0.85, while an ordinary picture has text, a sky or a menu near 1.
- Colors made for BT.709 stay inside BT.709 when their codes are read as BT.2020 PQ. The strong colors of an ordinary picture do not.

In a simulation of made-up pictures, HDR10 with peaks from 600 to 4000 nits was found in 16 of 16 runs and ordinary pictures with white were ruled out in 16 of 16. Ordinary pictures that show neither white nor strong colors can look alike, and HDR10 graded to a 10000-nit peak is not recognized. So a game that is not on the list is never guessed at: a wrong hint there would lead to a blinding picture. For a listed one it needs 30 readings, takes the hint back when white shows up, and never does more than suggest. The setting itself can be chosen for any game.

## On the PC and the device

- **Console.** The library page of such a game says what to do on this PC. With a real HDR display: **Play it on** that display (`display-output`, `virtual-display-mode` = `disabled`, `dd-configuration-option` = `ensure_active`), with **Undo**. Without one: what to connect.
- **Reading the picture as HDR10 is a second click**, on the same card. On the first start on the real display HDR is still off in the game, and its ordinary picture read as HDR10 would be far too bright. Undo takes both back: the settings from before the click are saved with the game (`hdr-display-before`) and put back exactly. Settings the player chose by hand, before or since, are never removed.
- **Nightjar.** Stream Doctor's answer carries the problems `hdr_needs_real_display` and `hdr_picture_unlabelled` and the remedies `hdr_display` and `hdr10_picture` ([Native API](../native-api.md)). Older apps read them as unknown and show nothing. `hdr10_picture` lasts for the stream; `hdr_display` is saved and needs **Host control**.

## Not proven yet

- No game was streamed with this. The GPU tests and the Windows composition test exist and have not run (`gpu_streams_hdr10_codes_taken_for_srgb_like_a_labelled_capture`, `windows_takes_unlabelled_hdr10_codes_for_srgb`).
- That each listed game leaves its picture unlabeled on both vendors. If one names its color space, the check stays silent and only the display matters.
- NVIDIA: built from the public header, not run on such a card.
- AMD Direct Capture refuses a 10-bit picture on a display it knows as SDR and leaves it to Windows Graphics Capture.
- A device that asks for a virtual display itself, or `always_use_virtual_display`, wins over the game's real display.

## Sources

NVIDIA [nvapi.h](https://github.com/NVIDIA/nvapi) and AMD [amd_ags.h](https://github.com/GPUOpen-LibrariesAndSDKs/AGS_SDK) (both MIT), AMD [display-library](https://github.com/GPUOpen-LibrariesAndSDKs/display-library) (headers and the samples VirtualDisplay and EDIDSampleTool), Microsoft [IDXGIOutput5::DuplicateOutput1](https://learn.microsoft.com/windows/win32/api/dxgi1_5/nf-dxgi1_5-idxgioutput5-duplicateoutput1), and the reports [moonlight-qt#1285](https://github.com/moonlight-stream/moonlight-qt/issues/1285) (washed out on a real HDR output), [Apollo#390](https://github.com/ClassicOldSong/Apollo/issues/390) (an HDR dummy plug unlocked the switch) and [Vibepollo#324](https://github.com/Nonary/Vibepollo/issues/324). The list of games is from players' reports; only Elden Ring's calls are traced in public that we know of. Read for facts; no code was taken over.
