# Sounding the seabed

A ship sends a short pulse of sound straight down. A fraction of a second
later, the hull hears an echo. How much water lies beneath it?

## The return journey

```mermaid
sequenceDiagram
    participant H as Hull
    participant S as Seabed
    H->>S: Sound pulse
    S-->>H: Reflected pulse
```

The clock measures the **round trip**. If sound travels at speed $c$ and
the echo returns after time $t$, the depth below the transducer is

$$
d = \frac{c\,t}{2}.
$$

With $c = 1500$ metres per second and an echo after $0.24$ seconds, the
pulse has travelled $360$ metres. The seabed is **180 metres** below the
instrument.

## Reading a transect

As the ship crosses a ridge, echoes arrive sooner. On the far side, the
wait grows longer again. Each measurement gives one point on a profile
of the seabed.

| Position | Echo time | Depth |
| :--- | ---: | ---: |
| Western slope | 240 ms | 180 m |
| Ridge crest | 120 ms | 90 m |
| Eastern slope | 200 ms | 150 m |

## From signal to chart

```mermaid
flowchart LR
    A[Echo time] --> C[Depth]
    B[Sound speed] --> C
    C --> D[Profile]
    E[Ship position] --> D
```

The numbers above assume a constant sound speed. Temperature, salinity
and pressure all affect that speed. Survey crews measure it at different
depths, then use those measurements to refine the profile.

> A one percent error in sound speed produces a one percent error in
> depth. At the western slope that amounts to 1.8 metres.
