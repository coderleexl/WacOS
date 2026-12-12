# 原版 Rust「系统设置」Linux 移植规格

审计基线：本仓库 `rust-teste/apps/ajustes` 与 `rust-teste/comum`，2026-12-08。此文记录**原版已有行为与几何**，不是完成声明。Linux 已新增独立原生设置窗口、五页模型和 Tahoe/Golden 的滚动内容模糊，具体实现与验证范围见 [FIDELITY.md](FIDELITY.md)。尚未接通的系统能力在页面禁用，完整四主题和所有设置页仍待移植。

## 原始证据与截图

| 证据 | 已核对内容 |
|---|---|
| [main.rs](../apps/ajustes/src/main.rs) | 窗口、侧栏、toolbar、控件、布局、命中、滚动、持久化通知 |
| [modelo.rs](../apps/ajustes/src/modelo.rs) | `Page → Group → Row`；Row 的 Value/Toggle/Popup/Slider/Link/Button/Custom、height、no_line、gg、enabled、default mark |
| [paginas.rs](../apps/ajustes/src/paginas.rs#L1055) | Appearance，Golden 风格预览，Leopard Appearance |
| [paginas2.rs](../apps/ajustes/src/paginas2.rs#L44) | Transparency & Effects；[Control Center](../apps/ajustes/src/paginas2.rs#L421) |
| [paginas3.rs](../apps/ajustes/src/paginas3.rs#L74) | Customize Dock、Desktop & Dock；[侧栏条目](../apps/ajustes/src/paginas3.rs#L1401) |
| [tahoe.rs](../comum/src/tahoe.rs#L399)、[semaforo.rs](../comum/src/semaforo.rs)、[leopard.rs](../comum/src/leopard.rs)、[app2d.rs](../comum/src/app2d.rs#L972) | 连续圆角、滚动边缘模糊、traffic lights、Leopard 金属、壁纸染色 |

已直接查看以下原图，未重新截取用户桌面：

| 原图 | 实际呈现，不能用通用设置面板替代 |
|---|---|
| [Tahoe](../../docs/screenshots/system-settings.png) | 深色 Wallpaper 页；内缩玻璃侧栏、圆胶囊搜索、连续大圆角；toolbar 的前后按钮在同一胶囊内 |
| [Golden Gate](../../docs/screenshots/golden-gate-system-settings.png) | 深色 Appearance 页；实色侧栏、玻璃预览图、三个外观小卡、10 个强调色、图标样式和文件夹颜色 |
| [Sequoia](../../docs/screenshots/sequoia-system-settings.png) | Wallpaper 页；更窄侧栏、紧凑行、矩形搜索、独立前后箭头、工具栏分隔线 |
| [Leopard](../../docs/screenshots/leopard-system-preferences.png) | 715×640 的 System Preferences 网格、四条灰色分类带、金属 toolbar、Show All、右侧搜索；无侧栏 |

截图是项目已有参考，未保证与当前源码同一提交。Tahoe/Sequoia 图是 Wallpaper 页，不能当作三个目标页的全页像素基准；当前源码还增加了 Dynamic Island 条目，部分旧截图没有。几何优先引用当前 Rust 源码；对字体/抗锯齿/透明材质做截图验收时固定字体、DPI、背景和窗口状态。

本轮按 graphify 技能先生成了临时 AST 图（846 nodes、2668 edges、43 communities，`/tmp/wacos-settings-graph`），确认页面构建、绘制、设置通知的连接；没有修改原 Windows 源码，也没有将临时图作为产品依赖。文中数值均再核对源码，关系图不代替源代码证据。

## 四主题窗口与坐标

以下全部是 **DIP/逻辑点**，不是屏幕物理像素。根位置 `(0,0)` 是自绘 client 左上角；物理采样乘实际 pixels-per-point，不能再乘一次 zoom。来源：[apply_window_theme](../apps/ajustes/src/main.rs#L2691)、[初始尺寸](../apps/ajustes/src/main.rs#L3414)。

| 项目 | Sequoia | Tahoe | Golden Gate | Leopard |
|---|---:|---:|---:|---:|
| 默认窗口 W×H | 715×640 | 801×625 | 740×690 | 715×640 |
| 最小有效恢复尺寸 | 680×420 | 680×420 | 680×420 | 680×420 |
| sidebar width | 215 | 247 | 231 | 无侧栏 |
| toolbar height | 52 | 52 | 52 | 56 |
| sidebar row | 28 | 32 | 32 | 网格 pitch 84、row 82 |
| 普通内容 row | 38 | 42 | 37.5 | Toggle 24，其余 30；不是现代 row 值 |
| 带图标 row | 42 | 42 | 49 | 走 Leopard form |
| group radius | 8 | 11 | 11 | 无现代圆角 group box |
| search nominal y | 52 | 52 | 62 | toolbar 内 y31–51 |
| account y / h | 90 / 50 | 90 / 50 | 96 / 50 | 无 account header |
| 自绘 window radius | 系统边框决定 | 26；最大化 0 | 16；最大化 0 | 系统边框决定 |

原版恢复 `ajustes-janela.txt` 时要求仍与显示器可见区域有至少 200×100 物理像素交集，限制到工作区；默认窗居中并向上移 20 DIP，窗口高不超过工作区高减 60 DIP。Linux 保留尺寸/恢复意图，用本机显示器与工作区信息替换 Win32 坐标来源。

### 现代侧栏与 toolbar

来源：[draw_sidebar](../apps/ajustes/src/main.rs#L1592)、[draw_search](../apps/ajustes/src/main.rs#L1556)、[render_pagina](../apps/ajustes/src/main.rs#L2148)。

- Tahoe 玻璃面板为 `(7,7,side_w−1,floor(H−7))`，连续圆角 19；Golden 为整列 `(0,0,side_w,H)`，实色，不套 Tahoe 浮动玻璃。Sequoia 是整列系统 acrylic 加轻色蒙层。
- 账号区域 x10..side_w−10，高50；头像中心 `(30,y+25)`、半径17；名字 x54、y+8..26，副文 y+25..41；之后 y+=60。账号来源改为 Linux 账户，替换 “Conta do Windows” 文案。
- 同组 row 连续排，换组加12。普通 selection rect x10..side_w−10；Tahoe x13..side_w−8。圆角 Sequoia6 / Tahoe9 / Golden8。20×20 图标 x14..34；文本 x42..side_w−14。
- sidebar ids 的相关顺序：`geral → acessibilidade → aparencia → inteligencia → central → ilha → dock → telas → protetor → spotlight → fundo`；保留原顺序/分组，未实现页面不冒充可用。
- 搜索 rect：Sequoia `(10,52,side_w−10,80)`、r6；Tahoe `(15,50,side_w−9,82)`、r16；Golden `(10,61,side_w−10,90)`、r14.5。焦点外扩1.5、3宽accent .55；caret 周期530ms。搜索匹配标题、关键字、组标题、行label/detail/options，含原葡语和译文；不是只匹配侧栏标题。非空搜索隐藏账号，列表从 search_y+42 开始。
- 前后箭头中心 `(side_w+28,25)`、`(side_w+64,25)`；stroke1.7，±6高；hit rect 分别 `(side_w+14,10,+44,40)`、`(+50,10,+80,40)`。Tahoe/Golden 的外胶囊 `(side_w+10,8,side_w+82,42)`，中间竖线 x+46、y17..33。
- title 左边为 side_w+88（Sequoia）或+94（Tahoe/Golden）；y0..50，右边 W−20。前后历史可回到子页；选择新侧栏清掉 forward 分支，滚动回0；没有发现页面滑入或交叉淡入动画，不能擅自添加。
- toolbar/侧栏上缘是**滚动内容的模糊消隐**。`scene_draw` 用 sigma12 Gaussian，内容清晰部分在 band 最后45%淡入；模糊层alpha从.30到.85再到0；内容 toolbar band=62，fade=content alpha.9。它和采样窗口背后桌面的玻璃是不同 pass，不能拿壁纸模糊冒充滚动文字模糊。
- Linux [scroll_glass.rs](src/scroll_glass.rs) 已接入两套透明离屏场景（复用实际 egui 字体/图片网格），依次合成 sharp mask → Gaussian → fade。sigma=12 DIP×实际像素比例；D2D HARD 的输入边界是镜像采样，详见 [微软 Gaussian blur 文档](https://learn.microsoft.com/en-us/windows/win32/direct2d/gaussian-blur)。固定 egui_glow 0.33.3 的 begin/end callback 必须同一 PaintList 且不可夹入另一个 GL callback；工具栏与弹层在合成后绘制。GPU 对照验证数学和坐标，不宣称复现 D2D BALANCED 的全部内部优化。
- 账号区随侧栏一起滚动；侧栏原版直接滚动，不套用正文的平滑曲线。搜索结果不插分组间隔。点击侧栏行须在 search_y+28+6 下方，正文行须在 toolbar 下方；可绘制到工具栏背后的像素不扩大控件的点击区域。

### 内容组、行、滑块

来源：[row_height](../apps/ajustes/src/main.rs#L1016)、[draw_row](../apps/ajustes/src/main.rs#L1316)、[content layout](../apps/ajustes/src/main.rs#L2222)。

- 内容 x0=side_w+20、x1=W−20；Golden 特例 +21 / −20.5。第一组 y58，Golden y64.5，再减像素对齐 scroll（`round(scroll*scale)/scale`）。
- 无标题组间11，Golden10.5。有标题时普通标题18、底7，subtitle按11字号量高；后续有header组另加10。Golden “有title无subtitle”的后续组：间距57.5，title在间距30.5..48.5处，不能套统一11px间距。
- group 内分隔线两端内缩10，1 DIP高；`no_line`跳过。Tahoe/Golden group仅色块不描边；Sequoia 1 DIP轮廓。disabled 文本 alpha×.45。
- label 左10；可选图标22×22且文本再偏32；右10。detail 顶29，用11字号按实际宽度换行；row至少 `12+17+detail_text_height+9`。带默认标记 slider 行高再加14。
- Toggle：Tahoe/Golden 36×16轨道、20×12白胶囊thumb、内缩2，位于右10；Sequoia26×15、thumb半径6.5。整行是命中区；禁用不能触发。
- 常规 slider：轨道4高、最大宽240且不超过行宽一半；根据 label实际宽和端点文字继续缩窄，thumb半径9。默认值有tick和 “Padrão”，拖动距离默认位置6 DIP以内吸附；命中区左右额外10。若 label超长，需按原测量处理布局，不能写固定左栏宽遮盖轨道。
- Golden Appearance slider：轨道x=row.left+213..row.right−33.5，中心y15.75、5.75高；thumb20×16，拖动变25×20，内部重绘轨道按1.18×1.9放大形成透镜，并绘玻璃轮廓。端点图标x+199 / right−20；thumb行程两端各内缩10。
- 普通 Popup右侧是上下箭头（Tahoe 圆r10）；Golden `gg` popup是直径19.5圆，圆右距row.right为13.5（中心right−23.25），值距圆13，颜色点16直径。Button现代最小宽60；Tahoe24高胶囊，Sequoia22高/r5.5。

### Leopard 不是现代布局换肤

来源：[Leopard renderer](../apps/ajustes/src/main.rs#L1745)。内容背景RGB232；四分类 `Pessoal / Hardware / Internet e Rede / Sistema`，带交替 .93/.87灰色底，组高 `24+rows*82+6`；每行 `floor((W−24)/84)`图标。图标40×40，起点x14+col*84、分类y+24；标题下移42，类别标题在x12、y+4..22。图标来自 `icones/leopard/pref <id>.png`，fallback `pref geral.png`。

面板表单：左右20，第一行 y56+18；控件列 `20+max(170,(W−40)*.38)`，label靠右且带冒号；Toggle高24、其他30，再按detail追加。组间是暗1px+白1px刻线，前8后12；不是现代圆角盒。

toolbar金属梯度 active 197→150灰，inactive233→207，顶部高光220/241，底边64/135；title居中y0..22，13字号，白色浮雕偏移1px。箭头segment `(10,30,62,52)`，Show All x70、宽max(text+26,84)，右搜索 `(W−180,31,W−12,51)` 白胶囊。点击Show All或搜索回到网格。

## 配色、字体、traffic lights

色值为 straight RGBA，叠加在材质上的 alpha 不能先烘成固定不透明 RGB。静态tokens见 [src/theme.rs](src/theme.rs)，已接入设置窗口和 Dock；不代表整个 Shell 已完成四主题切换。

| token | 现代浅色基值 | 现代深色基值 |
|---|---|---|
| side | (.95,.95,.95,.25) | (0,0,0,.22) |
| content | (.925,.925,.925,1) | (.122,.125,.137,1) |
| text / text2 / text3 | 黑 .85 / .50 / .25 | 白 .88 / .55 / .28 |
| line | 黑 .08 | 白 .08 |
| group / group_line | 黑 .028 / .055 | 白 .035 / .07 |
| control | 白1 | 白.16 |
| divider | 黑.12 | 黑.55 |
| active selection | accent×.90 | accent×.82 |
| inactive selection | 黑.09 | 白.12 |
| selection text | active白1，否则黑.85 | 白1 |

Golden 覆盖：side浅RGB236,235,236 / 深43,41,40；content白 / RGB29,28,29；group黑.031 / 白.088；divider黑.06 / .50；active selection用accent原值。它不走wallpaper tint。Tahoe content加入壁纸24×24平均色去亮度后的色差：lum=.2126R+.7152G+.0722B，各差clamp±.3，乘浅.09/深.11后加base；受 `tingir_janelas` 控制。`acrilico` 浅(.9,.9,.91)/深(.17,.17,.18)是**不可合成时的退化色**，不能作为完成玻璃的依据。

Tahoe 可合成侧栏使用 `comum::tahoe` 原生材质，不能仅用上表 `side` 色块或 Shell 折射玻璃替代：Gaussian σ16 **物理像素**、HARD 镜像边界、饱和度1.65；face 浅 `(.95,.95,.955,.71)` / 深 `(.176,.176,.185,.74)`，各分量按原版量化到8位。减少透明度将 face alpha 改为 .97，仍经过该材质链；随后叠加浅白.18 / 深黑.10、原 panel 高光与连续圆角内外轮廓。与正文/侧栏滚动内容的 σ12 DIP 模糊是两套独立流程。完整出处见 [材质映射](artifacts/settings-native-frost-correction/source-mapping.md)。

Linux 候选 `ad5bdf90…` 已将 Tahoe 侧栏接到该 native frost 路径并按源取整面板底边；不再使用 Shell 的 `vidro_tinta/liquid_refracao/liquid_estilo`，减少透明度也不再替换为实色矩形。共享静态 native Gaussian 保持完整分辨率与有限核，配对采样支持 radius≤256、129个 `vec2`，超出则回退原核；普通 Shell 采样路径保留。[独立像素与冷绘制验证](artifacts/static-frost-prototype/VALIDATION.md)记录至多1个8位单位差异，不宣称 Windows D2D 逐像素一致。正式候选的168项应用测试、35场景GPU和Finder生命周期已过。

[Settings 原生侧栏专项](artifacts/settings-sidebar-material/run-20261208-234430-3zxrd9np/results.json)已通过浅/深及各自减少透明度共4种启动状态，保留12张实际窗口截图；真实 query 输入、账号/列表移除分别有图像断言。1×直边采样的 body MAE .25945–.27140/255、inner .23232–.26466/255、outer .26667–.33333/255，均满足原阈值。此[有界验证](tests/settings_sidebar_material.md)不替代动态设置切换、圆角/字体或实时背景验证；首轮输入未落下的失败记录保留。同一 oracle 和阈值也[正确拒绝旧214版的普通玻璃与实色侧栏](artifacts/settings-native-frost-correction/VALIDATION.md)。

独立的[完整动态交互回归](artifacts/native-frost-candidate/settings-ui/run-20261208-234624-gi4bo79m/results.json)已通过，保留32张原生截图和空日志，覆盖 Light/Dark/Auto、accent/减少透明度对 Shell 的实际更新、依赖控件、history、关闭/重开/重启持久化及控制中心菜单。[当前唯一实时预览](artifacts/native-frost-candidate/live-preview.json)已更新为同一 `ad5bdf90…`，PID2513838、一个root、日志为空；214为上一版历史记录。完整原版四主题、UI、动效和交互目标仍未完成。

Leopard强制浅色，正文黑.88、次文黑.55、第三层黑.30，group黑.04；不提供虚构 Leopard Dark 模式。`leopard::sidebar`虽存在共享代码，但真实Settings Leopard根本不绘sidebar。

字体来源 [create_formats](../apps/ajustes/src/main.rs#L746)：现代正文/侧栏13，次文11（换行），bold13 semibold，title15 display bold；symbol14、小symbol11.5；卡片标题13bold。字体顺序 `SF Pro Text → Inter → Segoe UI Variable Text → Segoe UI`；display `SF Pro Display → SF Pro Text → Inter → Segoe UI`。只有SF Pro Text用normal，其他fallback正文medium。Leopard用 `Lucida Sans Unicode`，正文13，bold12，note11，title13；源码说明原Mac为Lucida Grande。Linux必须按已安装/可分发字体选取，固定字体后重测文本宽度与换行，不自动假设SF或Segoe可用；图标优先原symbol矢量，不能拿缺失的Windows私用区glyph渲染成方框。

Traffic lights 来源 [draw_lights](../apps/ajustes/src/main.rs#L1503)、[semaforo](../comum/src/semaforo.rs#L167)：现代中心 `(23+23k,25)`、r7、hit18×18；Leopard `(14.5+21k,11)`、r7。颜色红(1,.373,.341)、黄(.996,.737,.18)、绿(.157,.784,.251)；inactive现代浅黑.16、深白.18，Leopard灰.75。hover显示×/−/+；close/minimize/maximize必须操纵**设置窗口**。Grafite将fill统一(.58,.58,.59)，Golden `mac27` 1x/2x图像与Leopard gel由 `semaforo::gloss`覆盖，不能只保留三个平面圆；Sequoia/Tahoe这里没有该gloss。

## Appearance 的原组顺序与设置键

原版三个现代主题都调用 `aparencia_golden()`，只有Leopard调用独立builder。

1. 外观组：Light/Dark/Auto custom row高85.5；三卡71.5×48.5，pitch82，top10.5，r7，selected outline扩2/r9/3宽；labels y61..77。Golden再放 Liquid Glass preview高196和36高tint slider；Tahoe放同preview及96高Clear/Tinted selector；Sequoia仅外观卡。
2. Theme组：color custom61高；10圆盘r11.75，pitch36，中心y21.25；selected外环r14.5/2.5宽；文字y36..52。Text highlight popup37.5高。
3. Icons & widgets：custom87.5高，dark样式时102.5；四卡29.5×29.5、pitch至少51.5且随译名宽+6扩展；dark额外Always/Auto radio。Folder color popup40高。
4. Windows组的滚动条；Transparency & Effects子页link；WacOS style popup。

预览图267.5×179.5，右内缩10，top11，r14，下方caption高34.5；原代码优先用户图片中的Golden Gate壁纸，fallback系统壁纸。Linux若缺此资源必须明确使用仓库可用替代并另做资源补齐验收，不能下载/复制私人图片伪装原资产。卡内三个胶囊、文字、玻璃蒙层按源码绘制。

| UI / 源码键 | 值与默认 | 影响与Linux映射 |
|---|---|---|
| Light/Dark/Auto：`aparencia_auto`、`tema` | auto默认0；选择auto写1；始终写`tema=auto` | 原版调用Windows系统亮暗，auto按本地7≤hour<19选浅色。Linux先明确定义WacOS自己的appearance source；系统同步仅经已有desktop adapter。`dark:bool`无法表达auto |
| WacOS style：`liquid_glass / golden_gate / leopard` | Golden1/1/0，Tahoe1/0/0，Sequoia0/0/0，Leopard0/0/1 | 切Golden另写`liquid_estilo=nitido`；切主题**不替换壁纸** |
| Liquid style：`liquid_estilo` | `nitido`(默认)/`tingido` | Clear/Tinted；reduce transparency禁用；Golden通过tint slider调材质 |
| Tint：`vidro_tinta` | 0..1，默认.5，两位小数 | 更新所有Shell玻璃；Appearance Golden slider和子页共用键 |
| Accent：`destaque` | 默认`azul`；`multicor,azul,roxo,rosa,vermelho,laranja,amarelo,verde,grafite,lavanda` | color chips与实际accent取值需区分：chip黄FFC726/灰989898，`accent()`黄FCB827/灰8C8C8C；multicor实际按亮暗退回007AFF/0A84FF |
| Text highlight：`realce_texto` / `realce_original` | 0自动，1..8颜色；original默认空 | Windows修改Hilight并备份原值；Linux应用内选择色单独实现，不写Windows注册表，不擅改全桌面主题 |
| Icon style：`estilo_icones` / `estilo_escuro_auto` | `padrao`默认，`escuro/transparente/tingido`；auto默认0 | 原版icons/widgets及Tahoe侧栏图标样式跟随；必须和Dock图标缓存失效一起接入 |
| Folder color：`cor_pastas` | −1自动，0..8：红/橙/黄/绿/薄荷/蓝/紫/粉/灰 | 对应原`GG_PASTAS`色表；只重着色普通folder，非任意app icon |
| Scrollbars | Windows `DynamicScrollbars`，非`ajustes.txt`键 | Linux新增明确的应用内scrollbar字段并保持原二选项：滚动时/始终 |
| Leopard menubar：`barra_translucida` | 默认1 | 只在Leopard Appearance出现；Aurora按钮单独明确更换壁纸 |

Transparency & Effects 顺序：条件平台提示 → Glass → Transparency → Effects → Performance。Material三卡92×58、gap16、row112；不应复用普通popup替代。

| 键 | 默认 / 范围 | 禁用与副作用 |
|---|---|---|
| `vidro_real` | 1 | 仅liquid&&!reduce&&!light_mode可用，真正桌面采样；fallback须显示实情 |
| `liquid_refracao` | .6，0..1 | default tick .6；仅liquid&&!reduce；原键不是`vidro_refracao` |
| `reduzir_transparencia` | 0 | disable LiquidGlass/real/refraction/tint相关控件，近不透明材质 |
| `barra_fundo` | 1 | 只在!reduce&&!liquid可改；Tahoe无该基础背景 |
| `barra_vidro / menu_vidro` | 0 / 0 | 仅liquid&&!reduce |
| `tingir_janelas` | 1 | app窗口壁纸染色；原版提示重新打开app后生效 |
| `genio / animar_abertura` | 1 / 1 | minimize Genie / opening bounce；不要误映射成同一个reduce_motion |
| `modo_leve` | `auto` / `1` / `0` | 当前Rust auto条件：电池供电或RAM≤10GiB或CPU≤4；文案说8GB，代码与文案有差异需明确处理，不默默“照文案”实现 |
| `vidro_economia` | 0 | 仅liquid&&!reduce；Linux用实际能力/电源信息定义，不复制Windows电源API |

“Restart Liquid Glass”是服务动作不是持久键；原版发送`ShellReiniciarVidro`。Linux应重新建立capture/GL resources，不能以重绘一帧冒充重启服务。

## Desktop & Dock 的原组顺序与键

来源：[mesa_dock](../apps/ajustes/src/paginas3.rs#L192)。首组Dock的行顺序严格为：Size → Magnification → Magnification size → Position → Monitor → Hide → Hidden indicator bar → Minimize into app icon → Animate opening → Running indicators → Window preview → Preview size → Preview delay → Keep windows within shell bounds → Downloads → Customize Dock link。

| 键 | 默认 | 可选值/范围与条件 |
|---|---|---|
| `tamanho` | 48 | slider16..128，default48，整数 |
| `ampliacao` | 0 | toggle；与Linux旧`magnify`对应 |
| `ampliacao_tamanho` | 128 | slider16..256，default128；仅ampliacao1可改 |
| `dock_posicao` | `baixo` | `esquerda/baixo/direita` |
| `dock_monitor` | 空 | 空=主屏，`todos`=所有屏，其余原Windows设备名；Linux换稳定output id，单屏禁用 |
| `ocultar` | `0` | `0`从不、`1`自动、`inteligente`窗口靠近时、`desligado`完全关闭且不保留工作区 |
| `dock_barra_oculto` | 1 | 仅自动/智能隐藏可改 |
| `dock_minimizar_no_icone` | 0 | 最小化缩到app icon；需要window manager真实支持 |
| `animar_abertura / indicadores` | 1 / 1 | 和Customize Dock使用同一键 |
| `dock_previa` | 0 | 显示hover窗口预览 |
| `dock_previa_tamanho` | `m` | `p/m/g` |
| `dock_previa_atraso` | `250` | `80/250/600` ms |
| `limitar_janelas` | 1 | 拖放结束限制到menubar/Dock内；只能在Linux窗口管理能力支持时可用 |
| `dock_downloads` | 1 | Download folder item |

随后Desktop组：`mesa_icones=1`、Customize Desktop link、`clique_mostra_mesa=palco`（`1`总是/`palco`仅Stage Manager/`0`从不）。Windows组含系统snap开关、`encaixe_windows=0`、`seletor_finder=1`及默认浏览器系统设置link；Linux保留原组布局，但Windows专属操作使用有能力声明的桌面服务适配，不把本机GNOME/KDE设置窗口当作整个内置页。Stage Manager：`organizador=0`。Hot Corners：`canto_se/canto_sd/canto_ie/canto_id=nada`；选项 `nada,mission,janelas,mesa,launchpad,notificacoes,central,spotlight,bloquear,tela,nota`，拖动与fullscreen时不触发。

Customize Dock 子页原顺序：Size & spacing → Background → Items & animations → Icons → Restore Defaults。

| 键 | 默认/范围 |
|---|---|
| `dock_espaco / dock_margem / dock_folga` | 0[0..32] / 5[0..40] / 0[0..24] |
| `dock_raio` | Tahoe/Golden61，Sequoia/Leopard43；[0..100] |
| `dock_cor` | `auto/clara/escura/destaque`，默认auto |
| `dock_opacidade` | Tahoe/Golden39，其他45；[0..100] |
| `dock_finder / dock_launchpad` | 1 / 1 |
| `launchpad_icones` | `1/.85/.7`，默认1 |
| `launchpad_pastas` | 0 |
| `dock_separador / dock_separar_abertos / dock_icones_cinza / dock_rotulos` | 均1 |
| `dock_indicador / dock_indicador_tamanho` | `ponto/traco` 默认ponto；`normal/grande` 默认normal |
| `indicadores / animar_abertura / pulo_notificacao` | 均1 |

自定义图标目录原 `%APPDATA%/Shell/icones-dock`，按exe或app名称PNG，推荐512×512；Linux按desktop-entry id映射自己的XDG目录并保留原按钮。Restore Defaults仅清空五个数值键（espaco/margem/folga/raio/opacidade），重置cor=auto、indicador=ponto、launchpad/separador/separar_abertos/rotulos=1；**原版不会重置所有本页开关**。

Customize Desktop：`mesa_icone_tamanho`64[16..128]、`mesa_espaco`0[−20..80]、`mesa_texto`12[10..16]、`mesa_grade`0、`mesa_pilhas`0；`widget.tempo.on/relogio.on/calendario.on/mundial.on/sol.on`默认1，`widget.digital.on`默认0。这些是后续桌面实现的同一数据源，不能只存一个不产生效果的checkbox。

## Control Center 设置页（不是控制中心弹层）

来源：[central_controle](../apps/ajustes/src/paginas2.rs#L421)。以下组和顺序来自原数据源，所有带icon普通行在Golden高49、其他现代主题42，detail按文本增高。

| 组 | 行 / 键 / 默认 |
|---|---|
| Control Center Modules | Wi-Fi `barra_wifi=1`，Bluetooth `barra_bluetooth=0`，Sound `barra_som=0`，Spotlight `barra_spotlight=1`，Siri `barra_siri=1`；各为显示/不显示于菜单栏popup |
| Menu Bar | App icons：`barra_icones_todos=0`+`barra_seta=0`=收起在控制中心右键；0+1=»分组；1+0=全部菜单栏。随后`barra_icone_estilo=minimal`（original/minimal）、`barra_icone_cinza=1`、`barra_vidro=0` |
| System Usage | `barra_cpu/barra_gpu/barra_memoria/barra_disco`均0；每1秒更新；点击Activity Monitor。Linux磁盘含义要写清是空间占用率，不能误接成I/O速率 |
| Weather in Menu Bar | `barra_clima=0`，使用Weather app的地点 |
| 最后无标题组 | Clock `relogio_curto=0`（日/日期/时间 vs 仅时间）；`relogio_formato=auto/24/12`；`relogio_segundos=0`；`temperatura=auto/c/f`；`barra_desligada=0`；`barra_ocultar=0`；`barra_tela_cheia=1`；`barra_altura=padrao`（menor=theme−3，maior=theme+6）；`logo_barra=apple/windows`；`barra_embaixo=0`；`barra_todos_monitores=1`；`barra_privacidade=1` |

`barra_vidro`仅liquid&&!reduce&&!Leopard可用。`barra_embaixo`需要Dock下方且主屏，不适用Leopard；不能“设置成功”但不改变实际布局。隐私指示要接真实设备使用状态。Tray旧Windows通知区来源需Linux tray/status notifier backend，Siri/Windows logo等平台差异必须以产品文案和能力边界显式呈现，不能别名为无关命令。

## 交互、动效、持久化与Linux接线

- Toggle动画：[draw_row](../apps/ajustes/src/main.rs#L1352)，Tahoe/Golden响应.44s、阻尼.74，`w0=2π/.44; wd=w0*sqrt(1−.74²); t=1−exp(−.74*w0*s)*(cos(wd*s)+.74*w0/wd*sin(wd*s))`，450ms归1；其余150ms quadratic ease-out。thumb使用未截断spring位置，轨道颜色使用clamp位置。当前文档不把Leopard勾选也说成滑动switch。
- 细滚动：[T_ANIM](../apps/ajustes/src/main.rs#L3074) `scroll += (target−scroll)*(1−.55^(dt_ms/15))`，dt clamp1..60，误差<.5结束；显示scrollbar900ms，hover/drag变宽；页面导航立即换数据并scroll=0，未发现page transition。
- settings window打开/关闭/绿色按钮交给 `ampliacao::janela/revelar/alternar`，不是此页自己的animation曲线；Linux应和统一window manager对接，不凭此文件虚构开窗duration。
- 原版持久化：[comum/ajustes.rs](../comum/src/ajustes.rs)，UTF-8 BOM，按key排序`key=value\n`，仅首个`=`分隔，忽略#开头/无等号行，保留未知键与空值，trim行尾ASCII空格。保存.tmp+rename，5次重试。源路径 `%APPDATA%/Shell/ajustes.txt`；Linux使用XDG位置，需要显式导入/兼容层，不使用APPDATA模拟路径。
- [set_setting](../apps/ajustes/src/main.rs#L263) 每次写前重读共享文件以避免覆盖Shell新键；slider写磁盘/通知最多每120ms，130ms timer保证尾值，release flush。通知带精确key=value（原`WM_COPYDATA`，timeout500ms，fallback广播）。Linux集中store+变更事件，UI先响应，再让对应Shell服务消费，不在每个widget单独写文件。
- `ajustes_pagina`保留最后侧栏id；back/forward为窗口内历史。`--foto`只改内存，绝不改用户配置；Linux截图测试应同样使用隔离配置目录。
- [Linux settings.rs](src/settings.rs) 已扩展版本化 preferences 与未知字段保留、显式 Light/Dark/Auto、旧 dark/magnify 兼容和三方合并保存。迁移区分未设置与显式false；reduce_motion仍是Linux扩展，不等同genio或animar_abertura；保留pins、desktop ids、显式空布局和未知键。原版 BOM key=value 的导入/导出函数已有单元验证，目前没有自动读取或导入用户 Windows 配置。

Linux边界：渲染几何/颜色/材质交给原版port的GPU/egui绘制；X11可用已验证exclude-own-PID capture获取桌面背景，Wayland需要合规compositor/portal能力，不能将静态wallpaper fallback报告成实时背后窗口。菜单栏托盘、监视器、亮暗、设备、音量、系统窗口操作各由实际服务适配；未实现项禁用并给具体原因，而非假成功。Settings内部scroll-edge blur需要离屏渲染其自身内容，这与X11排除自己capture是并行机制。

## 完成验收条件

1. 四主题默认尺寸、搜索/侧栏/toolbar/content、三目标页与子页分别截图；固定原图背景与已安装字体，按上述源坐标抽样测量。Leopard必须为独立grid/form renderer；Golden不能误用Tahoe侧栏玻璃。
2. Light/Dark/Auto、四主题、Clear/Tinted、减少透明度、强调色、icon style组合变化能更新对应真实材料/控件，切主题不改变壁纸。两套颜色来源（chip vs accent）不被随意合并。
3. Toggle在0/75/150/300/450ms取帧；slider按下/拖动/松开取帧，检查透镜放大、thumb增长、default吸附与最终持久值；滚动检查文字经过toolbar时的12σ模糊消隐，不是静态遮罩。
4. 三页原顺序、group间距、图标行高、长中文/英文译文换行、禁用依赖、搜索详情关键词、back/forward、Show All都能实际操作。
5. 配置跨重启一致；连续拖动尾值不丢；不同组件同时更新不覆盖未知键；native平台不可用动作不会报告成功；preview旧状态迁移不丢pins或显式空Dock。
6. 独立Xvfb/隔离配置跑Settings与Shell联动测试，验证变化确实影响Dock/menubar/material；用户真实桌面预览另行有界验证，不用原图摆拍充当UI已完成。
