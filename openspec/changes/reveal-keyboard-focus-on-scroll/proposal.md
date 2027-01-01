## Why
The real reviewed preview 2c7e67b demonstrates a keyboard visibility defect at 200% text. The semantic focus is on "Choose destination…" or "Show technical details" but the outer scroll viewport remains at the top. In its actual 1160×820 captures, the destination button is clipped and the technical disclosure is entirely offscreen. A focused accessible name is insufficient for users with low vision.

## What Changes
- Reveal newly focused controls in the existing scrollable workspace using the control's actual GPUI layout bounds and minimal vertical scrolling.
- Retain every existing child layout, control ID, focus handle, named action, and accessible role. Cover all buttons, conditional/nested driver actions and the preview table.
- Reassess same-focus geometry once after text-scale or viewport-size changes, but never scroll simply because a focused element repaints; a user may manually scroll away. Guard deferred reveal against changed focus or user scroll, and clamp to legitimate scroll extents.
- Strengthen real AT-SPI qualification to check full client-viewport geometry of each focused control traversed at enlarged text and narrow widths, including reverse traversal, nested driver actions and manual scrolling independent of keyboard focus.

## Impact
A desktop presentation/accessibility correction only. No native conversion, driver, benchmark, package, release or verification semantics change. Actual hosted screenshots and interaction results remain required.
