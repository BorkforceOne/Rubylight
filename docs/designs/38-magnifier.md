# Magnifier lens over the stream (nightjar #309)

A small window over the stream shows one part of the picture enlarged, such as a minimap or small HUD text, while everything around it stays at its normal size. Pinch to zoom already enlarges the whole picture and pushes the rest off the screen.

Client only. No host change, protocol message, capability or launch parameter. Nothing is reserved in [00-protocol-reservations.md](00-protocol-reservations.md).

## 1. What the player gets

- A **Magnifier** tile on the Control Center's Picture page opens and closes the lens. It never opens by itself. As a grid tile it can also be put on Y, X, LB or RB inside the Control Center, and on the desktop's quick wheel.
- Dragging the lens moves it, a pinch or the mouse wheel over it changes the zoom (1.25× to 6×), the corner handle changes its size and the close button ends it.
- Touches, clicks and the wheel outside the lens reach the game as before. Nothing done on the lens reaches the PC, including a finger that starts on it and leaves it.
- It stays open across a reconnect of the same stream. Spot, size and zoom are kept on the device for the next stream, the open state is not.
- Where the picture never reaches the GPU as a texture, the tile stays visible and says which setting to change.

A gesture does not open it. In Direct touch the first finger already holds the mouse button on the PC before a second one could make it a pinch.

## 2. Geometry

The saved state is a **spot** in the picture (0 to 1 on each axis), a size and a zoom. Everything on screen follows from it (`nightjar_policy::magnifier`):

- `visible` is the part of the drawn picture that is on the screen: smaller than the picture with Fill, 1:1 or pinch zoom, smaller than the screen with bars.
- With `t` as the spot's position within `visible`, the lens is at `visible.x + t × (visible.w − lens.w)`. It is always whole and never over a bar.
- The lens shows the picture enlarged about the spot, which is the one point that does not move. A lens in a corner therefore shows that corner, every part of the picture can be reached, and the source rectangle is inside `visible` without a separate clamp.

Rotation, folding, a new window size, another video size mode and a panned picture change only `visible`. The spot stays, so the lens stays with the same thing in the game.

Size is kept as a fraction of the shorter side of `visible`, at least 112 dp on a side (room for two 48 dp targets) and at most 70 % of the visible side. If `visible` cannot hold the minimum there is no lens until it can.

## 3. How it is drawn

The renderers already draw the picture as one triangle through a viewport, or as one textured rectangle. The lens is **the same draw again** with the picture's rectangle enlarged about the spot and the output cut to the lens:

```
rect' = spot + (rect − spot) × zoom      scissor = lens
```

The same pipeline, descriptor sets, colour constants and push constants stay bound, so HDR, tone mapping, dither, the 3D LUT, Frame Warp's shift and the decoder's padding are right by construction. No shader, no render target, no second decode, no copy to the CPU. Both draws are in one command buffer or one swap, so the lens is never a frame behind the picture.

The renderer gets seven numbers: the lens rectangle and the spot as fractions of its surface, and the zoom. Closed is one flag test per frame.

An enlarged viewport may exceed the GPU's limit (`maxViewportDimensions`, `GL_MAX_VIEWPORT_DIMS`, 4096 at the least and usually 8192 or 16384). The renderer caps the zoom at the limit instead of drawing something wrong.

The frame, handle and close button are ordinary UI above the video. They follow the finger at once, the video a frame or two later. That shows while dragging only.

### When the PC sends no new picture

A still desktop may send nothing. A moved lens then needs a redraw of the picture on screen: at the next refresh, at most once per refresh, and only when no new picture came for 50 ms. While pictures arrive they carry the change, so a drag adds no presents to a running stream.

## 4. Which renderers

### Android

| Path | Magnifier | Why |
| --- | --- | --- |
| Vulkan (MediaCodec, "Render through Vulkan") | Yes | One render pass, second draw. Pre-rotation turns the lens rectangle with the picture |
| OpenGL: SGSR, FSR, packed 4:4:4, Frame Warp, 3D LUT | Yes | Second draw to the window. FSR enlarges its finished, sharpened output without filtering |
| PyroWave (own Vulkan renderer, with or without SGSR) | Yes | Second draw in the same render pass |
| Direct (MediaCodec into the SurfaceView) | No | The picture is never a texture. The tile names **Render through Vulkan** |
| Front buffer (either Vulkan renderer) | No | The display scans the image while it is drawn, a second draw would tear inside the lens. The tile names the front-buffer setting |
| Tunneled playback | No | Nightjar has no such path today. If one comes, it counts as Direct |
| Picture on an external display | No | Touch happens on another screen. The tile is not offered |

If a renderer gives up mid-stream (too slow, lost surface) and Direct takes over, the lens closes with the tile's explanation. The renderer is never switched just because the tile was pressed: that restarts the decoder.

### Desktop

`stream/render/lens.rs` draws it. While the lens is open the picture is drawn through its texture, so the paths that write straight into the back buffer step aside until it closes. Nothing restarts.

| Path | Magnifier | Why |
| --- | --- | --- |
| SDL's renderer drawing the video texture (Direct3D 11, SDL GPU on Vulkan and Metal, OpenGL) | Yes | `SDL_SetRenderClipRect` and the same draw into the enlarged rectangle, after any upscaler, enhancer or LUT |
| Windows' own Direct3D pass from the texture (`direct`), and the 3D LUT's | Yes | The same pass again with a scissor rectangle, so the lens has the picture's colours to the bit and the picture beside it does not change |
| Plane passes into the back buffer (`planes_gpu`, `direct_planes`) | Through the texture while open | They draw one texel to one pixel only. An open lens takes the path a scaled picture already takes, one conversion pass more |
| Linux "video only" PQ window target | Through SDL while open | SDL's own draws are dropped there |
| Packed 4:4:4 drawn without a texture (Windows) | Through the texture while open | Its pass owns the back buffer and takes no clip |
| KMS plane (`kms_scanout`) | No | No draw at all. The tile explains it |
| iPhone and iPad | Yes | Same SDL path. The lens gets a touch before `touch_modes` does |
| Apple TV, LG webOS | No | No pointer, and webOS has no texture |

## 5. What else is on the screen

- **HDR**: the lens has the picture's output colour space and constants. On HDR output it is as bright as the rest.
- **Upscaling**: SGSR runs again on the lens's pixels. FSR's lens reads the upscaled picture.
- **Video fit and crop**: through `visible`. No lens over black bars.
- **Rotation**: renderers that pre-rotate turn the lens rectangle by the same quarter turns.
- **Frame Warp**: the lens uses the shift its picture is drawn with. Redraws between pictures draw both.
- **Picture-in-picture**: the lens is hidden and returns with the other overlays.
- **Screenshots**: the lens is left out. The renderer drops it for the capture and draws it again as soon as the picture is copied.
- **Statistics overlay**: unchanged, and readable over the lens, whose view is empty between its border and buttons. GPU time includes the second draw.
- **Local cursor**: stays at its true position. Inside the lens it is not enlarged and points at the unenlarged picture, because clicks there do not go through the lens.
- **On-screen controls**: a touch on the lens is the lens's and never presses a button underneath. On Android the lens is drawn above them. On iPhone and iPad they are drawn above it, because Nightjar's interface lies above the whole picture. A keyboard opened later covers it. A press that began on a control stays with it.

## 6. Cost

Closed: one flag test per frame. Open: one more draw over the lens's pixels only. At its default size the lens covers about 8 % of a 20:9 phone screen. The bilinear passes are limited by pixels and take 0.5 to 1.5 ms for the whole screen on the devices noted in the renderer sources, so 0.05 to 0.15 ms is expected. SGSR and packed 4:4:4 cost more per pixel, still in proportion to the area. These are estimates to be measured before release.

Video shown by the display hardware stays there as long as the UI above it does not already force composition, which the statistics overlay and on-screen controls do too.

## 7. Input ownership

Every finger and the mouse belong to whoever they were pressed on, until they lift (`Magnifier::down`, `moved`, `up`). A finger that starts in the game stays the game's while crossing the lens. One that starts on the lens stays the lens's outside it and after the lens has closed.

| Press on | One finger or the mouse | Two fingers |
| --- | --- | --- |
| Close button | Lift on it closes. Leaving it does nothing | Both on the lens: pinch |
| Corner handle | Resizes about the opposite corner | Pinch |
| Anywhere else | Moves | Pinch: zoom only |

A cancelled gesture keeps what it has reached. Captured (relative) mouse input has no pointer and always goes to the PC. On a computer the lens beside the open Control Center still takes the mouse, which is then free, so a game that holds it does not lock the lens in place.

On a computer, iPhone and iPad `desktop/src/app/magnifier.rs` sees each event after the open Control Center and the floating button and before the stream. Direct pointer paths that skip the event loop are off while the lens is open.

On Android the lens is a view of its own size above the stream and the on-screen controls. Android then splits a gesture by where each finger lands, so both can be used at once.

Buttons need more, because Android sends each to the view under the pointer. `MagnifierButtons` keeps a button pressed on the lens, or while hovering over it, for the lens until it is let go, wherever that is, and asks which device pressed, not which tool: Android 14 reports a touchpad's click as a finger. It does the same for the keys that Android sends for a pen's buttons and a mouse's Back and Forward. A pen button still held as the pen touches down in the game is the game's from there.

## 8. Left out of the first version

- Opening it by pinch, or choosing what pinch does.
- Moving and zooming by controller. It needs a mode that takes the sticks from the game and a hint how to leave it. Proposal: while the Control Center is open with the lens on, the right stick moves it and LT/RT zoom. The Control Center already has the controller then, so nothing is taken from the game.
- A Steam Input Magnifier button that toggles it. The PC would have to intercept Windows Magnifier.
- More than one lens, round lenses, a lens on a second display.
- Direct, front buffer and KMS.

## 9. Tests

- `nightjar_policy::magnifier`: placement in corners, bars, fill and rotation, zoom and size limits, invalid saved values, hit testing, ownership until the last finger lifts, pinch, wheel, close.
- Host test `lens_draw_test.cpp`: enlarged viewport and scissor for all four rotations, the viewport limit, lens at the edges.
- `stream/render/lens.rs`: the cut and the enlarged rectangle, the drawing limit, when a still picture is drawn again. WARP (Windows' software Direct3D) compares the scissored pass pixel by pixel, inside and outside the lens.
- `desktop/src/app/magnifier.rs`: who owns a mouse button or finger, the wheel, a captured mouse, a reconnect.
- Android JVM: tile state and explanation per renderer, saved values, lens touches never reaching the connection.
- Devices before release: frame time with and without the lens at the display's top rate, HDR brightness inside and outside, both landscapes, a drag on a still desktop, reconnect, picture-in-picture, screenshot.
