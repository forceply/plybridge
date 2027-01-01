## Why
The published ScidVault 0.3.1 native writer can create fresh SI4 databases. PlyBridge needs a real independently verified SCID destination, not merely test fixture generation, and must preserve source data while handling a three-file database as one destination.

## What Changes
- Add fresh SI4 folder output to shared core, CLI and GPUI, explicitly distinguished from individual index file input.
- Stream portable canonical records directly from any admitted source, with strict default and separate explicit native-to-SCID portable projection approval.
- Stage all three members, validate entire reopened logical output, atomically publish one complete new folder without replacing existing paths.
- Add cancellation, bounded channel, collision, failed/unsupported records and independent official Scid export/readback qualification.

## Impact
- Shared conversion-workflow contract, native writer admission, desktop destination capability.
- No in-place writing, native SI3/SI5 writing, CBH/2CBH writing, unmeasured scale claims or release authorization.
