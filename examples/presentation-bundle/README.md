# AW-035:B 离线表现包

在仓库根目录运行：

```sh
cargo build -p assetweft-cli
TMPDIR="$(realpath "${TMPDIR:-/tmp}")" ./examples/presentation-bundle/verify_presentation_bundle.sh
```

需要 Node.js 和 Python 3。可用 `ASSETWEFT_BIN` 指定已构建的 CLI。脚本不接收位置参数，正常退出码为 0，stdout 只输出一行 JSON。临时 GLB、PNG、WAV 和 JSON 随脚本退出清除。

- 五种战斗动作采样经 retarget 四阶段检查，双角色固定时钟对照检查接触与分离。
- Q6 在 `BYTE` 锁模式下测量挂点世界空间漂移。0.5 mm 须通过，0.6 mm 须以超限原因返回 `FAIL/1`。另对两个 GLB 内相同挂点网格的 primitive、accessor、buffer view 和引用字节计算 SHA-256，摘要须相等。
- `assetweft q6-calibrate A.glb B.glb` 读取固定角色夹具两侧的 GLB/BIN，回执绑定两份原始 SHA-256 与 `Q6_Calibration` 五个关键帧。网格位置与索引、无纹理材质参数分别使用 G-DET-1 摘要。负零、索引位宽和显式材质默认值的编码变化须通过。顶点、索引绕序、材质和绝对容差内脚滑恶化分别触发失败。A/B 世界挂点偏移与旋转保留 0.5 mm / 0.1° 上限，错 clip、错采样时钟和不支持的锁字段返回 `INVALID_INPUT/2`。脚本的 `q6_calibration_ab` 来自 CLI 回执。适用范围见 [Assurance 契约](../../crates/assetweft-core/src/assurance/CONTRACT.md#q6-fixed-character-attachment-calibration)。
- 分别检查两类布料绑定、透明 flipbook、动作阶段绑定、Voice/SFX 溯源，以及 Unity、Unreal、Godot 的离线转换与纹理通道契约。取消后残留、GPL 进程内链接和数据纹理 sRGB 各须触发指定失败。
- Unity、Unreal、Godot 实时编辑器渲染、独立 TA 审核、可选 BGM 生成和 ASR/TTS 播放分别为 `NOT_RUN`。声音为合成 PCM 夹具，动作采样为固定时序，脸部表达在此刚性挂件对照中为 `INAPPLICABLE`。
