"""Draw a level comparison from the benchmark JSON without plotting dependencies."""
import json
from pathlib import Path
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent


def chart():
    inputs = [json.loads((HERE / f"results/{name}.json").read_text())["median"]
              for name in ("archive", "phone")]
    modes = ["0.2.0", "rnnoise", "draft-balanced", "fork-balanced", "light", "balanced", "maximum"]
    labels = ["0.2.0", "RNNoise", "Draft · Balanced", "Fork* · Balanced",
              "Light", "Balanced", "Maximum privacy"]
    lines = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="940" height="488" viewBox="0 0 940 488" role="img">',
        '<title>Keyboard-only peak reduction by processor and recording source</title>',
        '<rect width="940" height="488" fill="#f7f9fc"/>',
        '<g font-family="system-ui, sans-serif" font-size="16" fill="#182b40">',
        '<text x="27" y="41" font-weight="bold" font-size="24">Keyboard peak reduction (dB)</text>',
        '<text x="27" y="70">Median per batch · Higher means a quieter peak · Sound detection only</text>',
    ]
    scale = max(data[m]["peak_reduction_db"] for data in inputs for m in modes)
    if scale <= 0:
        raise ValueError("positive reductions required")
    for i, (mode, label) in enumerate(zip(modes, labels)):
        y = 139 + i * 42
        if mode == "balanced":
            lines.append(f'<rect x="18" y="{y-21}" width="902" height="39" fill="#e2edf6"/>')
        lines.append(f'<text x="28" y="{y+5}">{escape(label)}</text>')
    for j, (data, color, title) in enumerate(zip(inputs, ["#176e80", "#5744aa"],
                                                ["Archive · 500 clips", "Phone · 36 recordings"])):
        x = 210 + 358*j
        lines.append(f'<text x="{x}" y="108" font-weight="bold" fill="{color}">{title}</text>')
        for i, mode in enumerate(modes):
            y = 139 + i * 42
            v = data[mode]["peak_reduction_db"]
            if v < 0:
                raise ValueError("this chart requires non-negative reductions")
            width = v / scale * 258
            lines.append(f'<rect x="{x}" y="{y-9}" width="{width:.2f}" height="16" fill="{color}"/>')
            lines.append(f'<text x="{x+width+9:.2f}" y="{y+5}">{v:.2f}</text>')
    lines.extend([
        '<text x="27" y="445" font-size="15">* Reconstructed fork. No timing helper or password shield in these runs.</text>',
        '<text x="27" y="468" font-size="15">Peak reduction does not measure speech quality or confidentiality.</text>',
        '</g></svg>',
    ])
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    (HERE / "levels.svg").write_text(chart(), encoding="utf-8")
