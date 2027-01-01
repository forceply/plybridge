# Optimize durable PlyByte staging

Private fresh output is currently committed in four-game transactions. Real verified conversion is dominated by durable writing, not logical decode. Increase bounded transaction amortization while preserving exact readback, non-replacing atomic publication, error/cancellation reporting and source immutability.

## Scope
- Keep native PlyByte transactions durable.
- Select a measured bounded batch size on representative real input, with an estimated serialized-payload cap and isolated larger records.
- Preserve every verification/fidelity gate and exact committed-prefix reporting. No change to native format or public conversion contract.
