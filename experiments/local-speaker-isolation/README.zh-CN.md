# OpenLess 个人声纹隔离 MVP（实验版）

上游：Open-Less/openless，基于 `10d8b533b4832d20f7354f60c46b7fdf3b4c9e95`。实验分支 `feature/local-speaker-isolation`，未推送上游、未提 PR。

## 已实现和当前状态

- **可运行的独立测试程序**：Rust + sherpa-onnx 2.0.3，VoxLock INT8 先分离目标音，中文 CAM++ 再验证。CPU 本地推理，不从待转写语音自动建声纹。不包含线上转写服务。
- **OpenLess 接入代码**：macOS 普通麦克风听写的预录提升、普通开始两条路径。复用现有 Recorder（采集、混合与 MicYou DSP）和 OpenLess 转写器。设置入口为「设置 → 麦克风」识别设置中「个人声纹隔离（实验版）」。约 15 秒录入、重新录入、删除、开关、阈值可调。**Mac 端代码和打包脚本没有实机编译、安装或热键验收**。
- **这版不是边讲边出字**。VoxLock 内部是流式分帧，但接入采用稳定模式，松开快捷键后才在本地处理完整录音，再送入既有转写器。保护模式下本次录音不走 OpenLess 音频归档。其他入口（历史文件再转写、远程输入等）不属于这版保护承诺，不能把它当全系统麦克风过滤器。
- 默认关闭。开启需要样本和模型，且普通听写必须开启「稳定模式（先录音后识别）」。拒绝、模型缺失或校验错误、子进程异常、超时或格式错误时不把原始 PCM 交给转写。删除声纹不会隐式关闭隔离，必须重新录入或主动关闭。极短语音可能被拒绝。相似音色、重叠及高噪声仍可能导致误放行或误拒绝，不是身份认证。
- 注册 WAV 保存在本机用户专用目录（打包脚本设为 `~/Library/Application Support/OpenLess Speaker Lab/speaker-isolation/profile.wav`，目录 0700、文件 0600）。通过 App 录入，不调用 ASR；录音和样本通过内存管道交给本地辅助程序。不是加密存储，文件删除不代表系统备份被清理。若还要求**通过验证后的听写音频和转写文字也不上传**，请选择已配置的本地 ASR，勿打开云端润色、云端回退或同步。这些独立功能仍由 OpenLess 自身的设置决定。

## 先运行 Linux 验证程序

在仓库根目录：

```bash
D=experiments/local-speaker-isolation
"$D/build-linux-cli.sh"                    # 若用交付包的 Linux x86_64 二进制可跳过
"$D/fetch-models.sh" "$D/work/models"        # 首次联网；用 SHA-256 校验三个 ONNX
B="$D/target/release/openless-speaker-gate"  # 或交付目录的 linux-x86_64/openless-speaker-gate
"$B" check-models "$D/work/models"
# 自己准备 10～20 秒只有本人说话的录音，转为 16 kHz / mono / signed PCM16 WAV。
ffmpeg -i 录入原声.m4a -ac 1 -ar 16000 -c:a pcm_s16le 录入.wav
ffmpeg -i 测试录音.m4a -ac 1 -ar 16000 -c:a pcm_s16le 测试.wav
"$B" enroll 录入.wav 本地声纹.wav
"$B" process "$D/work/models" 本地声纹.wav 测试.wav 已验证片段.wav 0.50
```

输出为本地 WAV 加 JSON 计时及各窗口分数；返回 0 表示有通过片段并生成新文件，3 表示无通过片段且不生成音频，2 表示错误且不生成音频。若本地运行时崩溃则可能是其他非零值，亦不会进入 OpenLess ASR。不能复用旧输出文件。`enroll` 对同一登记路径是原子替换。建议文件放在自己控制的本地目录，不要放同步盘。不提供已激活的真实声纹或个人录音。

## 复现测试

```bash
D=experiments/local-speaker-isolation
mkdir -p "$D/work/fixtures"
curl -fL 'https://github.com/k2-fsa/sherpa-onnx/releases/download/speech-enhancement-models/sherpa-onnx-voxlock-int8.tar.bz2' -o "$D/work/voxlock-fixtures.tar.bz2"
tar -xf "$D/work/voxlock-fixtures.tar.bz2" -C "$D/work/fixtures"
python3 "$D/smoke.py" \
  --bin "$D/target/release/openless-speaker-gate" --models "$D/work/models" \
  --fixtures "$D/work/fixtures/sherpa-onnx-voxlock-int8/test_wavs"
```

另有 `score_trials.py`，对本地 JSONL 人工标注试验计算按条次的误放行、误拒绝、重叠背景字词泄漏率和中文 CER。每行字段：`condition`、`mode`（`gate` / `baseline`）、`target_present`、`accepted`、`reference`、`transcript`。可选 `background_text_leaked` 和 `extra_ms`。被拒绝条目的 transcript 应为空；目标不存在的样例不计入 CER。选择互不重复的录入、调参和测试录音；同麦、换麦、远距离、相似音色、重叠/音量差、短句、长段分别标注，避免把示例两人的结果当成 FAR/FRR。

## 在 Mac 生成测试安装镜像

先保留现有正式版，**不要覆盖现用配置**。用原生 macOS 14+ 的终端，准备 Xcode 命令行工具、Rust ≥1.99 和 Node.js/npm：

```bash
bash experiments/local-speaker-isolation/build-macos-test.sh
```

脚本构建当前体系结构的独立测试 App + DMG，使用另一个应用标识与数据目录，默认临时本地签名，不是公证发行包，不发布到任何远程。生成后先检查安装包与权限，再用一段普通话录音核对麦克风、热键、关闭和删除录入。在线发布及自动更新不在实验分支范围。详见 `TEST-REPORT.zh-CN.md`。

## 下一轮优先项

1. 原生 Mac 上先验收两个普通听写入口，并分别移走一个模型、模拟子进程退出、删除声纹、录制中修改阈值，确认无转写/粘贴和无录音归档；再测试关闭隔离恢复普通行为。
2. 做常驻本地推理进程，缓存校验过的模型和 CAM++ 录入向量；在录音期间持续跑 VoxLock，仍只输出已验证窗口，不能为省延迟临时放行原音。
3. 用留出的真实中文办公室录音做误放行、误拒绝、背景词漏入和 CER 的阈值扫描；再比较 1.25 秒门限与 VAD 驱动窗口，减少话被截断。标注单人/重叠、距离、实际麦克风和噪声，测试数据留在本地。
