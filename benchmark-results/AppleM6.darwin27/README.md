# Apple M6 measurements for BLAKE3-Servil 0.12.0 (bench-hashes 0.24)

These runs are of the dedicated timing Mac, a rented machine that runs nothing
else. Its provider's remote-desktop agent stays. Each run's load read quiet; the
map's section introductions and the overview show each run's own load.

| run | BLAKE3-Servil | measured | other programs' load |
|---|---|---|---|
| library (`20261129T084023Z-john-benchmark-rel012-v2-7215a17`) | `0.12.0+45a23f074c04` | November 29, 2026 | quiet; mean 0.06 CPUs; peak 0.44 |
| b3sum (`20261125T061134Z-john-b3sum-rel011v2-b9aefc1`) | `0.11.0+b9aefc11e1e4` | November 25, 2026 | quiet; mean 0.18 CPUs; peak 0.73 |
| crowd (`20261125T0654Z-devon-crowd-rel0110-b9aefc1-m6`) | `0.11.0+b9aefc11e1e4` | November 25, 2026 | the programs themselves |

All runs used mains power with low-power mode off. The library run used
`bench-hashes` `523e5c96` at BLAKE3-Servil `0.12.0`
(`45a23f074c045ba970b00cd1a96d568fee8f7138`, tag commit `7215a17e`).
The file paths name the runner's home as `<runner-home>`; every measured value
is as recorded. Earlier releases' Apple M6 records were of a shared workstation
of the same kind.
