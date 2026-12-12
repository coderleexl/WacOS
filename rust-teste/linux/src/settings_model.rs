//! Source-derived Settings data and navigation. No UI, device actions or disk I/O.
use crate::{settings::Settings, theme::Theme};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum PageId {
    Appearance,
    DesktopDock,
    CustomizeDock,
    ControlCenter,
    Transparency,
}
impl PageId {
    pub const ALL: [Self; 5] = [
        Self::Appearance,
        Self::DesktopDock,
        Self::CustomizeDock,
        Self::ControlCenter,
        Self::Transparency,
    ];
    pub const fn id(self) -> &'static str {
        match self {
            Self::Appearance => "aparencia",
            Self::DesktopDock => "dock",
            Self::CustomizeDock => "personalizar_dock",
            Self::ControlCenter => "central",
            Self::Transparency => "transparencia",
        }
    }
    pub const fn title(self) -> &'static str {
        match self {
            Self::Appearance => "外观",
            Self::DesktopDock => "桌面与程序坞",
            Self::CustomizeDock => "自定义程序坞",
            Self::ControlCenter => "控制中心",
            Self::Transparency => "透明度与效果",
        }
    }
    pub const fn original_title(self) -> &'static str {
        match self {
            Self::Appearance => "Aparência",
            Self::DesktopDock => "Mesa e Dock",
            Self::CustomizeDock => "Personalizar o Dock",
            Self::ControlCenter => "Central de Controle",
            Self::Transparency => "Transparência e Efeitos",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.id() == id)
    }
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Appearance => "circle.lefthalf.filled",
            Self::DesktopDock | Self::CustomizeDock => "dock.rectangle",
            Self::ControlCenter => "switch.2",
            Self::Transparency => "sparkles",
        }
    }
    pub const fn source_icon(self) -> u16 {
        match self {
            Self::Appearance => 1,
            Self::DesktopDock | Self::CustomizeDock => 0xE7F4,
            Self::ControlCenter => 0xE9E9,
            Self::Transparency => 0xE790,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Value,
    Toggle,
    Popup,
    Slider,
    Link,
    Button,
    Custom,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustomRow {
    AppearanceModes,
    Theme,
    GlassStyle,
    AccentColors,
    IconStyles,
    FolderColors,
    Material,
    Preview,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Action {
    RestoreDockDefaults,
    OpenDockIconFolder,
    RestartGlass,
    UseAurora,
}
#[derive(Clone, Debug)]
pub struct Choice {
    pub original_label: &'static str,
    pub label: &'static str,
    pub value: &'static str,
    pub enabled: bool,
    pub disabled_reason: Option<&'static str>,
}
#[derive(Clone, Debug)]
pub struct Row {
    pub id: &'static str,
    pub key: Option<&'static str>,
    pub label: &'static str,
    pub original_label: &'static str,
    pub detail: &'static str,
    pub original_detail: &'static str,
    pub fallback: &'static str,
    pub kind: Kind,
    pub options: Vec<Choice>,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub has_default: bool,
    pub enabled: bool,
    pub disabled_reason: Option<&'static str>,
    pub height: f32,
    pub no_line: bool,
    pub gg: bool,
    pub min_label: &'static str,
    pub max_label: &'static str,
    pub icon: u16,
    pub icon_color: u32,
    pub target: Option<PageId>,
    pub custom: Option<CustomRow>,
    pub action: Option<Action>,
    pub button: &'static str,
}
#[derive(Clone, Debug)]
pub struct Group {
    pub title: &'static str,
    pub original_title: &'static str,
    pub subtitle: &'static str,
    pub boxed: bool,
    pub rows: Vec<Row>,
}
#[derive(Clone, Debug)]
pub struct Page {
    pub id: PageId,
    pub title: &'static str,
    pub original_title: &'static str,
    pub groups: Vec<Group>,
}
/// Empty by default: storing a value alone never claims an implemented effect.
#[derive(Clone, Debug, Default)]
pub struct Capabilities {
    pub keys: BTreeSet<String>,
    pub actions: BTreeSet<Action>,
    pub light_mode_active: bool,
    pub multiple_monitors: bool,
}
impl Capabilities {
    pub fn allow(&mut self, key: impl Into<String>) {
        self.keys.insert(key.into());
    }
    pub fn supports(&self, key: &str) -> bool {
        self.keys.contains(key)
    }
}

pub fn page(id: PageId, settings: &Settings, theme: Theme, capabilities: &Capabilities) -> Page {
    let mut groups = match id {
        PageId::Appearance => appearance(settings, theme),
        PageId::DesktopDock => desktop_dock(settings),
        PageId::CustomizeDock => customize_dock(theme),
        PageId::ControlCenter => control_center(settings, theme),
        PageId::Transparency => transparency(settings, theme, capabilities),
    };
    for group in &mut groups {
        if group.rows.first().is_some_and(|r| r.id == "organizador") {
            group.subtitle = "其他应用显示在左侧区域，点击缩略图将应用移到前方。";
        }
        if id == PageId::ControlCenter && group.original_title == "Barra de Menus" {
            group.subtitle = "应用放入系统通知区域的图标；Linux 需要 StatusNotifier 适配器。";
        }
        for row in &mut group.rows {
            let (translated, original) = row_details(row.id);
            if row.detail.is_empty() {
                row.detail = translated;
            }
            row.original_detail = original;
            if row.enabled && row.kind != Kind::Value && row.custom != Some(CustomRow::Preview) {
                let supported = if let Some(action) = row.action {
                    capabilities.actions.contains(&action)
                } else if row.kind == Kind::Link {
                    row.target.is_some()
                } else {
                    row.key.is_some_and(|key| capabilities.supports(key))
                };
                if !supported {
                    row.enabled = false;
                    row.disabled_reason = Some(unavailable_reason(row.key.unwrap_or(row.id)));
                }
            }
            if row.id == "dock_monitor" {
                dependency(
                    row,
                    capabilities.multiple_monitors,
                    "当前未提供多个可用显示器",
                );
            }
            let labels = match row.id {
                "dock_espaco" => ("紧凑", "分开"),
                "dock_margem" | "dock_folga" => ("贴近", "远离"),
                "dock_raio" => ("直角", "胶囊"),
                "dock_opacidade" | "vidro_tinta" => ("透明", "不透明"),
                "liquid_refracao" => ("无", "强"),
                _ => ("小", "大"),
            };
            if row.kind == Kind::Slider && !row.gg {
                row.min_label = labels.0;
                row.max_label = labels.1;
            }
        }
    }
    Page {
        id,
        title: id.title(),
        original_title: id.original_title(),
        groups,
    }
}

fn row(
    id: &'static str,
    label: &'static str,
    original_label: &'static str,
    kind: Kind,
    fallback: &'static str,
) -> Row {
    Row {
        id,
        key: Some(id),
        label,
        original_label,
        detail: "",
        original_detail: "",
        fallback,
        kind,
        options: Vec::new(),
        min: 0.0,
        max: 1.0,
        default: 0.0,
        has_default: false,
        enabled: true,
        disabled_reason: None,
        height: 0.0,
        no_line: false,
        gg: false,
        min_label: "",
        max_label: "",
        icon: 0,
        icon_color: 0,
        target: None,
        custom: None,
        action: None,
        button: "",
    }
}
fn toggle(
    key: &'static str,
    label: &'static str,
    original: &'static str,
    fallback: &'static str,
) -> Row {
    row(key, label, original, Kind::Toggle, fallback)
}
fn slider(
    key: &'static str,
    label: &'static str,
    original: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> Row {
    let mut r = row(key, label, original, Kind::Slider, "");
    r.min = min;
    r.max = max;
    r.default = default;
    r.has_default = true;
    r
}
fn popup(
    key: &'static str,
    label: &'static str,
    original: &'static str,
    fallback: &'static str,
    choices: &[(&'static str, &'static str)],
) -> Row {
    let mut r = row(key, label, original, Kind::Popup, fallback);
    r.options = choices
        .iter()
        .enumerate()
        .map(|(index, (label, value))| Choice {
            original_label: source_options(key).get(index).copied().unwrap_or(value),
            label,
            value,
            enabled: true,
            disabled_reason: None,
        })
        .collect();
    r
}
fn custom(
    key: &'static str,
    label: &'static str,
    original: &'static str,
    kind: CustomRow,
    height: f32,
    fallback: &'static str,
) -> Row {
    let mut r = row(key, label, original, Kind::Custom, fallback);
    r.custom = Some(kind);
    r.height = height;
    r
}
fn link(
    id: &'static str,
    label: &'static str,
    original: &'static str,
    target: Option<PageId>,
) -> Row {
    let mut r = row(id, label, original, Kind::Link, "");
    r.key = None;
    r.target = target;
    r
}
fn button(
    id: &'static str,
    label: &'static str,
    original: &'static str,
    caption: &'static str,
    action: Action,
) -> Row {
    let mut r = row(id, label, original, Kind::Button, "");
    r.key = None;
    r.action = Some(action);
    r.button = caption;
    r
}
fn note(id: &'static str, text: &'static str, original: &'static str) -> Row {
    let mut r = row(id, text, original, Kind::Value, "");
    r.key = None;
    r
}
fn group(title: &'static str, original: &'static str, rows: Vec<Row>) -> Group {
    Group {
        title,
        original_title: original,
        subtitle: "",
        boxed: true,
        rows,
    }
}
fn icon(mut r: Row, glyph: u16, color: u32) -> Row {
    r.icon = glyph;
    r.icon_color = color;
    r
}
fn disabled(mut r: Row, reason: &'static str) -> Row {
    r.enabled = false;
    r.disabled_reason = Some(reason);
    r
}
fn dependency(r: &mut Row, allowed: bool, reason: &'static str) {
    if !allowed {
        r.enabled = false;
        r.disabled_reason = Some(reason);
    }
}
const COLORS: &[(&str, &str)] = &[
    ("自动", "0"),
    ("蓝色", "1"),
    ("紫色", "2"),
    ("粉色", "3"),
    ("红色", "4"),
    ("橙色", "5"),
    ("黄色", "6"),
    ("绿色", "7"),
    ("石墨色", "8"),
];

fn appearance(s: &Settings, t: Theme) -> Vec<Group> {
    let mut style = custom(
        "theme",
        "WacOS 风格",
        "Estilo do WacOS",
        CustomRow::Theme,
        0.0,
        "",
    );
    style.options = vec![
        ("macOS Golden Gate", "golden"),
        ("macOS Tahoe", "tahoe"),
        ("macOS Sequoia", "sequoia"),
        ("Mac OS X Leopard", "leopard"),
    ]
    .into_iter()
    .map(|(label, value)| Choice {
        original_label: label,
        label,
        value,
        enabled: true,
        disabled_reason: None,
    })
    .collect();
    if t == Theme::Leopard {
        return vec![
            group(
                "",
                "",
                vec![
                    popup(
                        "destaque",
                        "外观",
                        "Aparência",
                        "azul",
                        &[("蓝色", "azul"), ("石墨色", "grafite")],
                    ),
                    popup("realce_texto", "文本高亮颜色", "Cor de realce", "0", COLORS),
                    note(
                        "leopard_appearance_note",
                        "外观应用于按钮、菜单和窗口。",
                        "A aparência vale para os botões, menus e janelas.",
                    ),
                ],
            ),
            group(
                "",
                "",
                vec![
                    popup(
                        "scrollbars",
                        "显示滚动条",
                        "Mostrar barras de rolagem",
                        "scrolling",
                        &[("滚动时", "scrolling"), ("始终", "always")],
                    ),
                    toggle(
                        "barra_translucida",
                        "半透明菜单栏",
                        "Barra de menus translúcida",
                        "1",
                    ),
                ],
            ),
            group(
                "",
                "",
                vec![
                    style,
                    button(
                        "aurora",
                        "Leopard 壁纸",
                        "Papel de parede do Leopard",
                        "使用 Aurora",
                        Action::UseAurora,
                    ),
                ],
            ),
        ];
    }
    let reduce = s.enabled("reduzir_transparencia", false);
    let mut first = vec![custom(
        "appearance_source",
        "外观",
        "Aparência",
        CustomRow::AppearanceModes,
        85.5,
        "",
    )];
    if matches!(t, Theme::Tahoe | Theme::GoldenGate) {
        let mut preview = custom(
            "appearance_preview",
            "Liquid Glass",
            "Liquid Glass",
            CustomRow::Preview,
            196.0,
            "",
        );
        preview.key = None;
        dependency(&mut preview, !reduce, "关闭“减少透明度”后可预览玻璃效果");
        first.push(preview);
        let mut glass = if t == Theme::GoldenGate {
            let mut r = slider("vidro_tinta", "", "", 0.0, 1.0, 0.5);
            r.height = 36.0;
            r.gg = true;
            r.has_default = false;
            r
        } else {
            custom(
                "liquid_estilo",
                "",
                "Liquid Glass",
                CustomRow::GlassStyle,
                96.0,
                "nitido",
            )
        };
        glass.no_line = true;
        dependency(&mut glass, !reduce, "已开启减少透明度");
        first.push(glass);
    }
    let mut highlight = popup(
        "realce_texto",
        "文本高亮颜色",
        "Cor do realce do texto",
        "0",
        COLORS,
    );
    highlight.gg = true;
    highlight.height = 37.5;
    let mut folders = popup(
        "cor_pastas",
        "文件夹颜色",
        "Cor das pastas",
        "-1",
        &[
            ("自动", "-1"),
            ("红色", "0"),
            ("橙色", "1"),
            ("黄色", "2"),
            ("绿色", "3"),
            ("薄荷色", "4"),
            ("蓝色", "5"),
            ("紫色", "6"),
            ("粉色", "7"),
            ("灰色", "8"),
        ],
    );
    folders.gg = true;
    folders.height = 40.0;
    vec![
        group("", "", first),
        group(
            "主题",
            "Tema",
            vec![
                custom(
                    "destaque",
                    "颜色",
                    "Cor",
                    CustomRow::AccentColors,
                    61.0,
                    "azul",
                ),
                highlight,
            ],
        ),
        group(
            "",
            "",
            vec![
                custom(
                    "estilo_icones",
                    "图标与小组件风格",
                    "Estilo de ícones e widgets",
                    CustomRow::IconStyles,
                    if s.value("estilo_icones", "padrao") == "escuro" {
                        102.5
                    } else {
                        87.5
                    },
                    "padrao",
                ),
                folders,
            ],
        ),
        group(
            "窗口",
            "Janelas",
            vec![popup(
                "scrollbars",
                "显示滚动条",
                "Mostrar barras de rolagem",
                "scrolling",
                &[("滚动时", "scrolling"), ("始终", "always")],
            )],
        ),
        group(
            "",
            "",
            vec![icon(
                link(
                    "transparencia",
                    "透明度与效果",
                    "Transparência e Efeitos",
                    Some(PageId::Transparency),
                ),
                0xE790,
                0x0A84FF,
            )],
        ),
        group("", "", vec![style]),
    ]
}

fn desktop_dock(s: &Settings) -> Vec<Group> {
    let mut magnification = slider(
        "ampliacao_tamanho",
        "放大尺寸",
        "Tamanho da ampliação",
        16.0,
        256.0,
        128.0,
    );
    dependency(
        &mut magnification,
        s.enabled("ampliacao", false),
        "先开启放大",
    );
    let mut hidden_bar = toggle(
        "dock_barra_oculto",
        "隐藏时显示指示条",
        "Mostrar barra quando o Dock estiver oculto",
        "1",
    );
    dependency(
        &mut hidden_bar,
        matches!(s.value("ocultar", "0"), "1" | "inteligente"),
        "仅自动隐藏时可用",
    );
    let mut hide = popup(
        "ocultar",
        "隐藏程序坞",
        "Ocultar o Dock",
        "0",
        &[
            ("从不", "0"),
            ("自动", "1"),
            ("窗口靠近时", "inteligente"),
            ("关闭（不显示）", "desligado"),
        ],
    );
    hide.options[2].enabled = false;
    hide.options[2].disabled_reason = Some("尚未实现窗口遮挡检测");
    let dock = vec![
        slider("tamanho", "尺寸", "Tamanho", 16.0, 128.0, 48.0),
        toggle("ampliacao", "放大", "Ampliação", "0"),
        magnification,
        popup(
            "dock_posicao",
            "屏幕上的位置",
            "Posição na tela",
            "baixo",
            &[("左侧", "esquerda"), ("底部", "baixo"), ("右侧", "direita")],
        ),
        popup(
            "dock_monitor",
            "程序坞显示器",
            "Monitor do Dock",
            "",
            &[("主显示器", ""), ("所有显示器", "todos")],
        ),
        hide,
        hidden_bar,
        toggle(
            "dock_minimizar_no_icone",
            "最小化到应用图标",
            "Minimizar janelas no ícone do aplicativo",
            "0",
        ),
        toggle(
            "animar_abertura",
            "打开应用时显示动画",
            "Animar aplicativos ao abrir",
            "1",
        ),
        toggle(
            "indicadores",
            "显示正在运行的应用指示器",
            "Mostrar indicadores de aplicativos abertos",
            "1",
        ),
        toggle(
            "dock_previa",
            "悬停时显示窗口预览",
            "Mostrar a prévia das janelas ao parar o ponteiro",
            "0",
        ),
        popup(
            "dock_previa_tamanho",
            "预览尺寸",
            "Tamanho da prévia",
            "m",
            &[("小", "p"), ("中", "m"), ("大", "g")],
        ),
        popup(
            "dock_previa_atraso",
            "显示预览的延迟",
            "Abrir a prévia",
            "250",
            &[("立即", "80"), ("片刻后", "250"), ("稍慢", "600")],
        ),
        toggle(
            "limitar_janelas",
            "将窗口保持在菜单栏与程序坞之间",
            "Manter as janelas entre a barra de menus e o Dock",
            "1",
        ),
        toggle(
            "dock_downloads",
            "在程序坞显示下载文件夹",
            "Mostrar a pasta Downloads no Dock",
            "1",
        ),
        link(
            "personalizar_dock",
            "自定义程序坞…",
            "Personalizar o Dock…",
            Some(PageId::CustomizeDock),
        ),
    ];
    let corners = &[
        ("无", "nada"),
        ("Mission Control", "mission"),
        ("应用窗口", "janelas"),
        ("桌面", "mesa"),
        ("Launchpad", "launchpad"),
        ("通知中心", "notificacoes"),
        ("控制中心", "central"),
        ("Spotlight", "spotlight"),
        ("锁定屏幕", "bloquear"),
        ("显示器休眠", "tela"),
        ("快速备忘录", "nota"),
    ];
    vec![group("程序坞","Dock",dock),group("桌面","Área de Trabalho",vec![toggle("mesa_icones","显示桌面图标","Mostrar ícones na mesa","1"),link("personalizar_mesa","自定义桌面…","Personalizar a Mesa…",None),popup("clique_mostra_mesa","点击壁纸显示桌面","Clicar no papel de parede para mostrar a mesa","palco",&[("始终","1"),("仅在台前调度中","palco"),("从不","0")])]),group("窗口","Janelas",vec![disabled(toggle("window_snap","拖到屏幕边缘排列窗口","Arrastar janelas para as bordas da tela para organizar","0"),"需要 Linux 窗口管理器集成"),disabled(toggle("encaixe_windows","使用系统窗口贴靠","Usar o encaixe do Windows (Snap)","0"),"Windows Snap 不适用于 Linux"),toggle("seletor_finder","没有窗口时也在应用切换器显示访达","Mostrar o Finder no Alt+Tab mesmo sem janelas","1"),link("default_browser","默认浏览器","Navegador padrão",None)]),group("","",vec![toggle("organizador","台前调度","Organizador Visual","0")]),group("触发角","Cantos Ativos",vec![popup("canto_se","左上角","Canto superior esquerdo","nada",corners),popup("canto_sd","右上角","Canto superior direito","nada",corners),popup("canto_ie","左下角","Canto inferior esquerdo","nada",corners),popup("canto_id","右下角","Canto inferior direito","nada",corners),note("hot_corners_note","将指针移到屏幕角落执行操作。拖动或应用全屏时不触发。","Leve o ponteiro até um canto da tela para fazer a ação. Não funciona arrastando nem com um app em tela cheia.")])]
}

fn customize_dock(t: Theme) -> Vec<Group> {
    let glass = matches!(t, Theme::Tahoe | Theme::GoldenGate);
    let mut reset = group(
        "",
        "",
        vec![button(
            "restore_dock",
            "",
            "Restaurar o Padrão",
            "恢复默认",
            Action::RestoreDockDefaults,
        )],
    );
    reset.boxed = false;
    let mut icons = button(
        "dock_icon_folder",
        "自定义图标",
        "Ícones próprios",
        "打开文件夹…",
        Action::OpenDockIconFolder,
    );
    icons.detail =
        "在应用图标目录中放入以 desktop-entry ID 命名的 PNG。推荐 512 × 512；需要图标替换适配器。";
    vec![
        group(
            "尺寸与间距",
            "Tamanho e Espaço",
            vec![
                slider(
                    "dock_espaco",
                    "图标间距",
                    "Espaço entre os ícones",
                    0.0,
                    32.0,
                    0.0,
                ),
                slider(
                    "dock_margem",
                    "与屏幕边缘的距离",
                    "Distância da borda da tela",
                    0.0,
                    40.0,
                    5.0,
                ),
                slider(
                    "dock_folga",
                    "最大化窗口上方的间距",
                    "Espaço acima das janelas maximizadas",
                    0.0,
                    24.0,
                    0.0,
                ),
            ],
        ),
        group(
            "背景",
            "Fundo",
            vec![
                slider(
                    "dock_raio",
                    "圆角",
                    "Arredondamento dos cantos",
                    0.0,
                    100.0,
                    if glass { 61.0 } else { 43.0 },
                ),
                popup(
                    "dock_cor",
                    "玻璃颜色",
                    "Cor do vidro",
                    "auto",
                    &[
                        ("自动", "auto"),
                        ("浅色", "clara"),
                        ("深色", "escura"),
                        ("强调色", "destaque"),
                    ],
                ),
                slider(
                    "dock_opacidade",
                    "玻璃不透明度",
                    "Opacidade do vidro",
                    0.0,
                    100.0,
                    if glass { 39.0 } else { 45.0 },
                ),
            ],
        ),
        group(
            "项目与动画",
            "Itens e Animações",
            vec![
                toggle("dock_finder", "显示访达", "Mostrar o Finder", "1"),
                toggle(
                    "dock_launchpad",
                    "显示 Launchpad",
                    "Mostrar o Launchpad",
                    "1",
                ),
                popup(
                    "launchpad_icones",
                    "Launchpad 图标尺寸",
                    "Tamanho dos ícones do Launchpad",
                    "1",
                    &[("大", "1"), ("中", "0.85"), ("小", "0.7")],
                ),
                toggle(
                    "launchpad_pastas",
                    "Launchpad 文件夹",
                    "Pastas no Launchpad",
                    "0",
                ),
                toggle("dock_separador", "显示分隔线", "Mostrar a divisória", "1"),
                toggle(
                    "dock_separar_abertos",
                    "单独显示未固定的运行中应用",
                    "Separar os apps abertos que não estão no Dock",
                    "1",
                ),
                toggle(
                    "dock_icones_cinza",
                    "将非标准图标放入灰色方框",
                    "Pôr os ícones fora do formato num quadrado cinza (Tahoe e Golden Gate)",
                    "1",
                ),
                toggle(
                    "dock_rotulos",
                    "悬停时显示名称",
                    "Mostrar o nome ao passar o ponteiro",
                    "1",
                ),
                popup(
                    "dock_indicador",
                    "运行指示器",
                    "Indicador de app aberto",
                    "ponto",
                    &[("点", "ponto"), ("线", "traco")],
                ),
                popup(
                    "dock_indicador_tamanho",
                    "指示器尺寸",
                    "Tamanho do indicador",
                    "normal",
                    &[("正常", "normal"), ("大", "grande")],
                ),
                toggle(
                    "indicadores",
                    "显示正在运行的应用指示器",
                    "Mostrar indicadores de aplicativos abertos",
                    "1",
                ),
                toggle(
                    "animar_abertura",
                    "打开应用时显示动画",
                    "Animar aplicativos ao abrir",
                    "1",
                ),
                toggle(
                    "pulo_notificacao",
                    "收到通知时跳动",
                    "Pular quando chega uma notificação",
                    "1",
                ),
            ],
        ),
        group("图标", "Ícones", vec![icons]),
        reset,
    ]
}

fn control_center(s: &Settings, t: Theme) -> Vec<Group> {
    let show = [("在菜单栏显示", "1"), ("不在菜单栏显示", "0")];
    let modules = vec![
        ("barra_wifi", "Wi‑Fi", "Wi‑Fi", "1", 0xE701, 0x0A84FF),
        (
            "barra_bluetooth",
            "蓝牙",
            "Bluetooth",
            "0",
            0xE702,
            0x0A84FF,
        ),
        ("barra_som", "声音", "Som", "0", 0xE767, 0xAF52DE),
        (
            "barra_spotlight",
            "Spotlight",
            "Spotlight",
            "1",
            0xE721,
            0x8E8E93,
        ),
        ("barra_siri", "Siri", "Siri", "1", 0xE720, 0xAF52DE),
    ]
    .into_iter()
    .map(|(key, label, original, fallback, glyph, color)| {
        icon(popup(key, label, original, fallback, &show), glyph, color)
    })
    .collect();
    let mut glass = icon(
        toggle(
            "barra_vidro",
            "Liquid Glass 菜单栏",
            "Barra de menus de vidro (Liquid Glass)",
            "0",
        ),
        0xE790,
        0x0A84FF,
    );
    dependency(
        &mut glass,
        matches!(t, Theme::Tahoe | Theme::GoldenGate) && !s.enabled("reduzir_transparencia", false),
        "需要 Liquid Glass，且关闭减少透明度",
    );
    let mut usage = group(
        "系统使用率",
        "Uso do Sistema",
        vec![
            icon(toggle("barra_cpu", "CPU", "CPU", "0"), 0xE950, 0x8E8E93),
            icon(toggle("barra_gpu", "GPU", "GPU", "0"), 0xE7F4, 0x8E8E93),
            icon(
                toggle("barra_memoria", "内存", "Memória", "0"),
                0xE964,
                0x8E8E93,
            ),
            icon(
                toggle("barra_disco", "磁盘", "Disco", "0"),
                0xEDA2,
                0x8E8E93,
            ),
        ],
    );
    usage.subtitle = "每秒更新使用率。磁盘表示已占用空间比例，点击打开活动监视器。";
    let mut weather = group(
        "菜单栏天气",
        "Tempo na Barra de Menus",
        vec![icon(
            toggle("barra_clima", "天气", "Tempo", "0"),
            0xE753,
            0x0A84FF,
        )],
    );
    weather.subtitle = "显示天气应用所选位置的天气和温度。";
    let mut bottom = toggle(
        "barra_embaixo",
        "将菜单栏放在程序坞旁",
        "Barra de menus embaixo, junto do Dock",
        "0",
    );
    bottom.detail = "需要程序坞位于主显示器底部；不适用于 Leopard。";
    dependency(
        &mut bottom,
        t != Theme::Leopard
            && s.value("dock_posicao", "baixo") == "baixo"
            && s.value("dock_monitor", "").is_empty(),
        "需要主显示器底部程序坞，且不使用 Leopard",
    );
    let tail = vec![
        popup(
            "relogio_curto",
            "时钟",
            "Relógio",
            "0",
            &[("星期、日期和时间", "0"), ("仅时间", "1")],
        ),
        popup(
            "relogio_formato",
            "时间格式",
            "Formato da hora",
            "auto",
            &[
                ("自动", "auto"),
                ("24 小时", "24"),
                ("12 小时（AM/PM）", "12"),
            ],
        ),
        toggle("relogio_segundos", "显示秒数", "Mostrar os segundos", "0"),
        popup(
            "temperatura",
            "温度",
            "Temperatura",
            "auto",
            &[
                ("自动", "auto"),
                ("摄氏度（°C）", "c"),
                ("华氏度（°F）", "f"),
            ],
        ),
        toggle(
            "barra_desligada",
            "关闭菜单栏",
            "Desligar a barra de menus",
            "0",
        ),
        toggle(
            "barra_ocultar",
            "自动隐藏和显示菜单栏",
            "Ocultar e mostrar a barra de menus automaticamente",
            "0",
        ),
        toggle(
            "barra_tela_cheia",
            "全屏时显示菜单栏",
            "Mostrar a barra de menus em tela cheia",
            "1",
        ),
        popup(
            "barra_altura",
            "菜单栏高度",
            "Altura da barra de menus",
            "padrao",
            &[("较小", "menor"), ("标准", "padrao"), ("较大", "maior")],
        ),
        popup(
            "logo_barra",
            "菜单栏标志",
            "Logo da barra de menus",
            "apple",
            &[("Apple", "apple"), ("Windows", "windows")],
        ),
        bottom,
        toggle(
            "barra_todos_monitores",
            "在所有显示器显示菜单栏",
            "Mostrar a barra de menus em todos os monitores",
            "1",
        ),
        toggle(
            "barra_privacidade",
            "显示麦克风和摄像头使用指示",
            "Mostrar o uso do microfone e da câmera",
            "1",
        ),
    ]
    .into_iter()
    .map(|r| {
        let glyph = match r.id {
            "relogio_formato" | "relogio_segundos" => 0xE916,
            "temperatura" => 0xE9CA,
            "barra_desligada" | "barra_ocultar" | "barra_altura" => 0xE8A7,
            "barra_tela_cheia" => 0xE740,
            "logo_barra" => 0xE782,
            "barra_embaixo" => 0xE90E,
            "barra_todos_monitores" => 0xE7F4,
            "barra_privacidade" => 0xE720,
            _ => 0xE787,
        };
        let color = if r.id == "barra_privacidade" {
            0xFF9500
        } else {
            0x8E8E93
        };
        icon(r, glyph, color)
    })
    .collect();
    let mut first = group("控制中心模块", "Módulos da Central de Controle", modules);
    first.subtitle = "选择控制中心模块何时也在菜单栏显示。";
    vec![
        first,
        group(
            "菜单栏",
            "Barra de Menus",
            vec![
                icon(
                    popup(
                        "tray_mode",
                        "应用图标",
                        "Ícones dos aplicativos",
                        "hidden",
                        &[
                            ("收起（右键控制中心）", "hidden"),
                            ("集中在 » 菜单", "grouped"),
                            ("始终在菜单栏", "all"),
                        ],
                    ),
                    0xE71D,
                    0x8E8E93,
                ),
                icon(
                    popup(
                        "barra_icone_estilo",
                        "菜单栏图标风格",
                        "Estilo dos ícones da barra de menus",
                        "minimal",
                        &[("原始", "original"), ("简约", "minimal")],
                    ),
                    0xE790,
                    0x8E8E93,
                ),
                icon(
                    toggle(
                        "barra_icone_cinza",
                        "原始图标使用灰度滤镜",
                        "Filtro em tons de cinza para ícones originais",
                        "1",
                    ),
                    0xE771,
                    0x8E8E93,
                ),
                glass,
            ],
        ),
        usage,
        weather,
        group("", "", tail),
    ]
}

fn transparency(s: &Settings, t: Theme, c: &Capabilities) -> Vec<Group> {
    let liquid = matches!(t, Theme::Tahoe | Theme::GoldenGate);
    let reduce = s.enabled("reduzir_transparencia", false);
    let light = c.light_mode_active || s.value("modo_leve", "auto") == "1";
    let mut material = custom(
        "material",
        "材质",
        "Material",
        CustomRow::Material,
        112.0,
        "",
    );
    dependency(&mut material, !reduce, "已开启减少透明度");
    let mut lg = toggle(
        "liquid_glass",
        "Liquid Glass",
        "Liquid Glass",
        if liquid { "1" } else { "0" },
    );
    dependency(&mut lg, !reduce, "已开启减少透明度");
    let mut real = toggle(
        "vidro_real",
        "实时玻璃（折射）",
        "Vidro real (refração)",
        "1",
    );
    real.detail = "采样窗口背后的实际画面，并在玻璃边缘折射；关闭时使用磨砂材质。";
    dependency(
        &mut real,
        liquid && !reduce && !light,
        "需要 Liquid Glass，且关闭减少透明度和轻量模式",
    );
    let mut refraction = slider(
        "liquid_refracao",
        "边缘折射",
        "Refração nas bordas",
        0.0,
        1.0,
        0.6,
    );
    dependency(
        &mut refraction,
        liquid && !reduce,
        "需要 Liquid Glass，且关闭减少透明度",
    );
    let mut restart = button(
        "restart_glass",
        "玻璃变暗、变黑或停止更新时重新创建玻璃资源。",
        "Se o vidro ficar fosco, preto ou parado, refaz o Liquid Glass sem reiniciar o Shell.",
        "重新启动 Liquid Glass",
        Action::RestartGlass,
    );
    dependency(
        &mut restart,
        liquid && !reduce,
        "需要 Liquid Glass，且关闭减少透明度",
    );
    let mut glass_rows = vec![material, lg];
    if reduce {
        glass_rows.push(note("reduce_glass_note","已开启减少透明度，玻璃接近不透明。关闭后可调整玻璃选项。","Reduzir transparência está ligado: deixa o vidro quase opaco e trava o Liquid Glass e o vidro real."));
    }
    glass_rows.push(real);
    if liquid && !reduce && light {
        glass_rows.push(note(
            "light_glass_note",
            "轻量模式正在使用磨砂材质。关闭轻量模式后可使用实时玻璃。",
            "O Modo leve está ligado e deixa o vidro fosco.",
        ));
    }
    glass_rows.extend([refraction, restart]);
    let mut glass = group("玻璃", "Vidro", glass_rows);
    glass.subtitle = "应用于程序坞、菜单栏、菜单、控制中心、Spotlight 和桌面面板。";
    let mut tint = slider(
        "vidro_tinta",
        "玻璃不透明度",
        "Transparência do vidro",
        0.0,
        1.0,
        0.5,
    );
    dependency(&mut tint, !reduce, "已开启减少透明度");
    let mut bar = toggle(
        "barra_fundo",
        "显示菜单栏背景",
        "Mostrar fundo da barra de menus",
        "1",
    );
    dependency(
        &mut bar,
        !reduce && !liquid,
        "仅非 Liquid Glass 材质且关闭减少透明度时可用",
    );
    let mut bg = toggle(
        "barra_vidro",
        "Liquid Glass 菜单栏",
        "Barra de menus de vidro (Liquid Glass)",
        "0",
    );
    dependency(
        &mut bg,
        liquid && !reduce,
        "需要 Liquid Glass，且关闭减少透明度",
    );
    let mut mg = toggle(
        "menu_vidro",
        "Liquid Glass 菜单",
        "Menus de vidro (Liquid Glass)",
        "0",
    );
    dependency(
        &mut mg,
        liquid && !reduce,
        "需要 Liquid Glass，且关闭减少透明度",
    );
    let mut window_tint = toggle(
        "tingir_janelas",
        "允许壁纸为窗口着色",
        "Permitir tingir janelas com o papel de parede",
        "1",
    );
    window_tint.detail = "原版应用侧栏取壁纸的颜色；新打开的应用窗口生效。";
    let mut eco = toggle(
        "vidro_economia",
        "节能模式保留玻璃",
        "Manter o vidro na Economia de Energia",
        "0",
    );
    dependency(
        &mut eco,
        liquid && !reduce,
        "需要 Liquid Glass，且关闭减少透明度",
    );
    vec![glass,group("透明度","Transparência",vec![toggle("reduzir_transparencia","减少透明度","Reduzir transparência","0"),tint,bar,bg,mg,window_tint]),group("效果","Efeitos",vec![toggle("genio","最小化时使用神奇效果","Efeito gênio ao minimizar","1"),toggle("animar_abertura","打开应用时显示动画","Animar aplicativos ao abrir","1")]),group("性能","Desempenho",vec![popup("modo_leve","轻量模式","Modo leve","auto",&[("自动","auto"),("开启","1"),("关闭","0")]),note("light_mode_note","原版自动条件：电池供电、内存不超过 10 GiB 或 CPU 不超过 4 核。Linux 自动策略尚未接入。","Menos vidro e animações a 60 quadros por segundo. Automático usa bateria, até 10 GiB ou 4 núcleos (o texto original dizia 8 GB)."),eco])]
}

/// Original reset is deliberately narrower than all settings on the page.
pub fn restore_dock_defaults(settings: &mut Settings) {
    for key in [
        "dock_espaco",
        "dock_margem",
        "dock_folga",
        "dock_raio",
        "dock_opacidade",
    ] {
        settings.set_value(key, String::new());
    }
    for (key, value) in [
        ("dock_cor", "auto"),
        ("dock_indicador", "ponto"),
        ("dock_launchpad", "1"),
        ("dock_separador", "1"),
        ("dock_separar_abertos", "1"),
        ("dock_rotulos", "1"),
    ] {
        settings.set_value(key, value.into());
    }
}

fn unavailable_reason(key: &str) -> &'static str {
    match key {
        "dock_folga" | "limitar_janelas" => "尚未实现 Linux 工作区预留与窗口边界约束",
        "dock_previa" | "dock_previa_tamanho" | "dock_previa_atraso" => "尚未接入窗口缩略图预览",
        "dock_minimizar_no_icone" => "尚未实现最小化窗口到应用图标的行为",
        "barra_privacidade" => "尚未接入真实麦克风与摄像头使用状态",
        "barra_siri" => "Linux 语音助手尚未实现",
        "tray_mode" | "barra_icone_estilo" | "barra_icone_cinza" => {
            "尚未接入 Linux StatusNotifier 托盘"
        }
        "barra_cpu" | "barra_gpu" | "barra_memoria" | "barra_disco" => {
            "尚未接入系统使用率与活动监视器"
        }
        "barra_clima" | "temperatura" => "尚未接入天气应用与地点数据",
        "modo_leve" | "vidro_economia" => "尚未接入 Linux 电源与性能策略",
        "organizador" => "台前调度尚未实现",
        "launchpad_pastas" => "应用文件夹尚未实现",
        "cor_pastas" => "尚未接入文件夹图标着色",
        "estilo_icones" => "尚未接入全部图标风格与缓存更新",
        "theme" => "对应的全局桌面主题尚未完整接入",
        _ => "此选项对应的 Linux 行为尚未接入",
    }
}

#[derive(Clone, Debug)]
pub struct SidebarItem {
    pub id: &'static str,
    pub label: &'static str,
    pub original_label: &'static str,
    pub keywords: &'static str,
    pub symbol: &'static str,
    pub group: u8,
    pub source_icon: u16,
    pub color: u32,
    pub page: Option<PageId>,
    pub disabled_reason: Option<&'static str>,
}
/// Original paginas3.rs sidebar_items order, including future scope. The battery
/// label can be replaced by the shell only after real battery discovery.
pub fn sidebar_items() -> Vec<SidebarItem> {
    let entries = [
        (
            "wifi",
            "Wi‑Fi",
            "Wi‑Fi",
            0,
            0xE701,
            0x0A84FF,
            "wifi",
            "wifi rede sem fio internet 无线网络",
        ),
        (
            "bluetooth",
            "蓝牙",
            "Bluetooth",
            0,
            0xE702,
            0x0A84FF,
            "",
            "fone mouse teclado dispositivos 设备",
        ),
        (
            "rede",
            "网络",
            "Rede",
            0,
            0xE774,
            0x0A84FF,
            "globe",
            "ethernet internet ip firewall vpn proxy 网络",
        ),
        (
            "energia",
            "能源",
            "Energia",
            0,
            0xE945,
            0x34C759,
            "bolt.fill",
            "energia bateria repouso suspender modo desempenho 电源 电池",
        ),
        (
            "geral",
            "通用",
            "Geral",
            1,
            0xE713,
            0x8E8E93,
            "gearshape.fill",
            "sobre atualização armazenamento data hora idioma início 通用 更新 存储",
        ),
        (
            "acessibilidade",
            "辅助功能",
            "Acessibilidade",
            1,
            0xE776,
            0x0A84FF,
            "accessibility",
            "narrador lupa legendas 辅助功能",
        ),
        (
            "aparencia",
            "外观",
            "Aparência",
            1,
            1,
            0x1C1C1E,
            "circle.lefthalf.filled",
            "tema escuro claro destaque cor appearance 外观 主题 颜色",
        ),
        (
            "inteligencia",
            "Apple Intelligence 与 Siri",
            "Apple Intelligence e Siri",
            1,
            0xE720,
            0xAF52DE,
            "apple.intelligence",
            "copilot fala voz assistente 语音助手",
        ),
        (
            "central",
            "控制中心",
            "Central de Controle",
            1,
            0xE9E9,
            0x8E8E93,
            "switch.2",
            "barra de menus relógio ícones microfone câmera control center 菜单栏 时钟 图标",
        ),
        (
            "ilha",
            "灵动岛",
            "Ilha Dinâmica",
            1,
            0xE7F4,
            0x1C1C1E,
            "menubar.dock.rectangle",
            "notch ilha dinâmica música timer copiado estante 灵动岛 音乐",
        ),
        (
            "dock",
            "桌面与程序坞",
            "Mesa e Dock",
            1,
            0xE7F4,
            0x1C1C1E,
            "dock.rectangle",
            "dock tamanho ampliação ocultar janelas desktop dock 放大 隐藏 窗口",
        ),
        (
            "telas",
            "显示器",
            "Telas",
            1,
            0xE706,
            0x0A84FF,
            "sun.max.fill",
            "monitor brilho resolução escala night shift 显示器 亮度",
        ),
        (
            "protetor",
            "屏幕保护程序",
            "Protetor de Tela",
            1,
            0xE8B9,
            0x32ADE6,
            "photo.on.rectangle.angled",
            "proteção de tela 屏保",
        ),
        (
            "spotlight",
            "Spotlight",
            "Spotlight",
            1,
            0xE721,
            0x8E8E93,
            "magnifyingglass",
            "pesquisa busca índice 搜索",
        ),
        (
            "fundo",
            "壁纸",
            "Imagem de Fundo",
            1,
            0xE771,
            0x30B0C7,
            "camera.macro",
            "papel de parede wallpaper 壁纸",
        ),
        (
            "notificacoes",
            "通知",
            "Notificações",
            2,
            0xEA8F,
            0xFF3B30,
            "bell.badge.fill",
            "avisos alertas 通知",
        ),
        (
            "som",
            "声音",
            "Som",
            2,
            0xE767,
            0xFF2D55,
            "speaker.wave.3.fill",
            "volume saída entrada alto-falante microfone 声音 音量",
        ),
        (
            "foco",
            "专注模式",
            "Foco",
            2,
            0xE708,
            0x5856D6,
            "moon.fill",
            "não incomodar 专注 勿扰",
        ),
        (
            "tempo",
            "屏幕使用时间",
            "Tempo de Uso",
            2,
            0xE916,
            0x5856D6,
            "hourglass",
            "família limites 屏幕时间",
        ),
        (
            "bloqueio",
            "锁定屏幕",
            "Tela Bloqueada",
            3,
            0xE72E,
            0x1C1C1E,
            "lock.fill",
            "bloqueio senha protetor 锁屏",
        ),
        (
            "privacidade",
            "隐私与安全性",
            "Privacidade e Segurança",
            3,
            0xE8D7,
            0x0A84FF,
            "hand.raised.fill",
            "localização câmera microfone permissões segurança 隐私 权限",
        ),
        (
            "senha",
            "Touch ID 与密码",
            "Touch ID e Senha",
            3,
            0xE928,
            0xFF2D55,
            "touchid",
            "windows hello digital pin senha 密码",
        ),
        (
            "usuarios",
            "用户与群组",
            "Usuários e Grupos",
            3,
            0xE716,
            0x0A84FF,
            "person.2.fill",
            "contas usuários 用户",
        ),
        (
            "contas",
            "互联网账户",
            "Contas de Internet",
            4,
            0x40,
            0x0A84FF,
            "at",
            "email e-mail contas 账户",
        ),
        (
            "jogos",
            "Game Center",
            "Game Center",
            4,
            0xE7FC,
            0x34C759,
            "gamecontroller.fill",
            "jogos xbox 游戏",
        ),
        (
            "nuvem",
            "iCloud",
            "iCloud",
            4,
            0xE753,
            0x32ADE6,
            "icloud.fill",
            "onedrive nuvem backup 云备份",
        ),
        (
            "teclado",
            "键盘",
            "Teclado",
            5,
            0xE765,
            0x8E8E93,
            "keyboard.fill",
            "repetição teclas digitação 键盘",
        ),
        (
            "mouse",
            "鼠标",
            "Mouse",
            5,
            0xE962,
            0x8E8E93,
            "computermouse.fill",
            "rastreamento clique rolagem 鼠标",
        ),
        (
            "trackpad",
            "触控板",
            "Trackpad",
            5,
            0xEFA5,
            0x8E8E93,
            "rectangle.and.hand.point.up.left.fill",
            "touchpad gestos 触控板",
        ),
        (
            "impressoras",
            "打印机与扫描仪",
            "Impressoras e Scanners",
            5,
            0xE749,
            0x8E8E93,
            "printer.fill",
            "imprimir scanner 打印 扫描",
        ),
        (
            "experimental",
            "实验性功能",
            "Experimental",
            6,
            0xE945,
            0xFF9500,
            "sparkles",
            "experimental teste beta barra de título botões shell login 实验",
        ),
        (
            "conta",
            "账户",
            "Conta",
            9,
            0xE77B,
            0x8E8E93,
            "person.fill",
            "conta usuário perfil 账户",
        ),
    ];
    entries
        .into_iter()
        .map(
            |(id, label, original_label, group, source_icon, color, symbol, keywords)| {
                let page = PageId::from_id(id);
                SidebarItem {
                    id,
                    label,
                    original_label,
                    keywords,
                    symbol,
                    group,
                    source_icon,
                    color,
                    page,
                    disabled_reason: page
                        .is_none()
                        .then_some("此设置页面尚未移植；保留原版目录范围"),
                }
            },
        )
        .collect()
}

#[derive(Clone, Debug)]
pub struct SettingsNavigation {
    pub current: PageId,
    pub query: String,
    pub scroll: f32,
    pub scroll_target: f32,
    back_stack: Vec<PageId>,
    forward_stack: Vec<PageId>,
}
impl SettingsNavigation {
    pub fn new(current: PageId) -> Self {
        Self {
            current,
            query: String::new(),
            scroll: 0.0,
            scroll_target: 0.0,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
        }
    }
    fn reset_scroll(&mut self) {
        self.scroll = 0.0;
        self.scroll_target = 0.0;
    }
    pub fn navigate(&mut self, page: PageId) {
        if page != self.current {
            self.back_stack.push(self.current);
            self.current = page;
            self.forward_stack.clear();
        }
        self.reset_scroll();
    }
    pub fn can_back(&self) -> bool {
        !self.back_stack.is_empty()
    }
    pub fn can_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }
    pub fn back(&mut self) -> bool {
        if let Some(page) = self.back_stack.pop() {
            self.forward_stack.push(self.current);
            self.current = page;
            self.reset_scroll();
            true
        } else {
            false
        }
    }
    pub fn forward(&mut self) -> bool {
        if let Some(page) = self.forward_stack.pop() {
            self.back_stack.push(self.current);
            self.current = page;
            self.reset_scroll();
            true
        } else {
            false
        }
    }
    pub fn set_query(&mut self, query: String) {
        if query != self.query {
            self.query = query;
            self.reset_scroll();
        }
    }
    pub fn scroll_by(&mut self, delta: f32, max: f32) {
        if delta.is_finite() && max.is_finite() {
            self.scroll_target = (self.scroll_target + delta).clamp(0.0, max.max(0.0));
        }
    }
    /// Original T_ANIM smoothing and snap threshold. Returns whether another
    /// frame is needed, with no invented page-transition animation.
    pub fn tick_scroll(&mut self, dt_ms: f32) -> bool {
        let dt = if dt_ms.is_finite() {
            dt_ms.clamp(1.0, 60.0)
        } else {
            15.0
        };
        self.scroll += (self.scroll_target - self.scroll) * (1.0 - 0.55f32.powf(dt / 15.0));
        if (self.scroll_target - self.scroll).abs() < 0.5 {
            self.scroll = self.scroll_target;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub page: PageId,
    pub row: Option<&'static str>,
}
/// Case- and Portuguese-accent-insensitive matching of both translations and
/// source labels. Whitespace tokens may match different fields in the same row.
fn normalized(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|ch| match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '‑' | '-' => ' ',
            other => other,
        })
        .collect()
}
pub fn matches_query(query: &str, fields: &[&str]) -> bool {
    let content = normalized(&fields.join(" "));
    normalized(query)
        .split_whitespace()
        .all(|word| content.contains(word))
}
pub fn search(
    query: &str,
    settings: &Settings,
    theme: Theme,
    capabilities: &Capabilities,
) -> Vec<SearchHit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    for id in PageId::ALL {
        let page = page(id, settings, theme, capabilities);
        let keyword = sidebar_items()
            .into_iter()
            .find(|side| side.page == Some(id))
            .map(|side| side.keywords)
            .unwrap_or("");
        if matches_query(query, &[page.title, page.original_title, keyword]) {
            result.push(SearchHit {
                page: id,
                row: None,
            });
        }
        for group in page.groups {
            for row in group.rows {
                let mut fields = vec![
                    page.title,
                    page.original_title,
                    group.title,
                    group.original_title,
                    group.subtitle,
                    row.label,
                    row.original_label,
                    row.detail,
                    row.id,
                    row.fallback,
                ];
                for option in &row.options {
                    fields.extend([option.label, option.original_label, option.value]);
                }
                if matches_query(query, &fields) {
                    result.push(SearchHit {
                        page: id,
                        row: Some(row.id),
                    });
                }
            }
        }
    }
    result
}

fn source_options(key: &str) -> &'static [&'static str] {
    match key {
        "ocultar" => &[
            "Nunca",
            "Automaticamente",
            "Quando uma janela encostar nele",
            "Desligado (nunca aparece)",
        ],
        "dock_posicao" => &["Esquerda", "Embaixo", "Direita"],
        "dock_monitor" => &["Tela principal", "Todos os monitores"],
        "dock_previa_tamanho" => &["Pequeno", "Médio", "Grande"],
        "launchpad_icones" => &["Grande", "Médio", "Pequeno"],
        "dock_previa_atraso" => &["Na hora", "Depois de um instante", "Devagar"],
        "clique_mostra_mesa" => &["Sempre", "Só no Organizador Visual", "Nunca"],
        "dock_cor" => &["Automática", "Clara", "Escura", "Cor de destaque"],
        "dock_indicador" => &["Ponto", "Traço"],
        "dock_indicador_tamanho" => &["Normal", "Grande"],
        "realce_texto" => &[
            "Automática",
            "Azul",
            "Roxo",
            "Rosa",
            "Vermelho",
            "Laranja",
            "Amarelo",
            "Verde",
            "Grafite",
        ],
        "cor_pastas" => &[
            "Automática",
            "Vermelho",
            "Laranja",
            "Amarelo",
            "Verde",
            "Menta",
            "Azul",
            "Roxo",
            "Rosa",
            "Cinza",
        ],
        "destaque" => &["Azul", "Grafite"],
        "scrollbars" => &["Ao rolar", "Sempre"],
        "modo_leve" => &["Automático", "Ligado", "Desligado"],
        "barra_wifi" | "barra_bluetooth" | "barra_som" | "barra_spotlight" | "barra_siri" => {
            &["Mostrar na Barra de Menus", "Não Mostrar na Barra de Menus"]
        }
        "tray_mode" => &[
            "Guardados (botão direito na Central de Controle)",
            "Agrupados no menu »",
            "Sempre na barra de menus",
        ],
        "barra_icone_estilo" => &["Original", "Minimal"],
        "relogio_curto" => &["Dia, data e hora", "Só a hora"],
        "relogio_formato" => &["Automático", "24 horas", "12 horas (AM/PM)"],
        "temperatura" => &["Automático", "Celsius (°C)", "Fahrenheit (°F)"],
        "barra_altura" => &["Menor", "Padrão", "Maior"],
        "logo_barra" => &["Maçã", "Windows"],
        "canto_se" | "canto_sd" | "canto_ie" | "canto_id" => &[
            "Nada",
            "Mission Control",
            "Janelas do Aplicativo",
            "Mesa",
            "Launchpad",
            "Central de Notificações",
            "Central de Controle",
            "Spotlight",
            "Bloquear Tela",
            "Descansar a Tela",
            "Nota Rápida",
        ],
        _ => &[],
    }
}

fn row_details(key: &str) -> (&'static str, &'static str) {
    match key {
        "dock_finder"=>("关闭后，只有访达打开窗口时才在程序坞中显示。","Desligado, o Finder só aparece no Dock com uma janela aberta."),
        "launchpad_pastas"=>("按住 Launchpad 图标，将它拖到另一图标上创建文件夹。","Segure um ícone do Launchpad e arraste-o sobre outro para criar uma pasta."),
        "liquid_glass"=>("macOS Tahoe 风格的玻璃：更少磨砂、更鲜明的边缘高光与更圆的角。","O vidro do macOS Tahoe: pouco fosco e mais vivo, com brilho nas bordas e cantos mais redondos."),
        "reduzir_transparencia"=>("让玻璃接近不透明，并停用 Liquid Glass。","Deixa o vidro quase opaco (e desliga o Liquid Glass)."),
        "barra_fundo"=>("关闭后，菜单栏仅显示后方壁纸，如同 Tahoe。","Desligado, a barra fica sem fundo, só com o papel de parede atrás (como no Tahoe)."),
        "barra_vidro"=>("在菜单栏后使用程序坞玻璃，让文字在不同壁纸上保持清晰。","O vidro do Dock atrás da barra de menus: as letras ficam legíveis em qualquer papel de parede."),
        "menu_vidro"=>("右键菜单、菜单栏菜单和程序坞菜单使用清透玻璃与边缘折射。","Os menus (clique direito, barra de menus e Dock) ficam com o vidro claro do Dock, com refração na borda."),
        "vidro_economia"=>("节能时保留透明玻璃，会增加电量消耗。","Com o Liquid Glass, o vidro continua transparente na bateria e com a Economia de Energia ligada, em vez da cor sólida. Gasta um pouco mais de bateria."),
        "barra_icone_cinza"=>("对原始菜单栏图标应用单色滤镜。简约风格只支持已有内置图标的应用。","Aplica um filtro monocromático aos ícones originais na barra de menus. O estilo Minimal usa ícones macOS integrados apenas para aplicativos compatíveis."),
        "barra_todos_monitores"=>("关闭后，仅主显示器保留菜单栏，其他显示器使用整个屏幕。","Desligado, a barra de menus fica só no monitor principal e os outros usam a tela inteira."),
        "barra_privacidade"=>("应用使用麦克风或摄像头时，在日期旁显示橙色或绿色圆点。","Uma bolinha laranja (microfone) ou verde (câmera) aparece ao lado da data enquanto um app usa um deles."),
        "barra_ocultar"=>("窗口可使用整个屏幕，将指针移到顶部时显示菜单栏。","As janelas usam a tela inteira. Leve o ponteiro até o topo da tela para a barra aparecer."),
        "barra_tela_cheia"=>("应用全屏时，将指针移到顶部显示菜单栏；游戏中不显示。","Com um app em tela cheia, leve o ponteiro até o topo da tela para a barra aparecer. Nunca em jogos."),
        "barra_desligada"=>("隐藏菜单栏并释放顶部空间。可通过 Spotlight 打开设置以恢复菜单栏。","A barra de menus não aparece e as janelas usam o topo da tela. Para ela voltar, desligue esta opção aqui."),
        _=>("",""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn find(page: &Page, id: &str) -> Row {
        page.groups
            .iter()
            .flat_map(|g| &g.rows)
            .find(|row| row.id == id)
            .unwrap()
            .clone()
    }
    fn all_capabilities() -> Capabilities {
        let s = Settings::default();
        let mut c = Capabilities::default();
        for id in PageId::ALL {
            for group in page(id, &s, Theme::Tahoe, &c).groups {
                for row in group.rows {
                    if let Some(key) = row.key {
                        c.allow(key);
                    }
                    if let Some(action) = row.action {
                        c.actions.insert(action);
                    }
                }
            }
        }
        c
    }
    #[test]
    fn source_sidebar_preserves_order_groups_and_unimplemented_scope() {
        let items = sidebar_items();
        assert_eq!(items.len(), 32);
        assert_eq!(
            items
                .iter()
                .filter_map(|item| item.page)
                .collect::<Vec<_>>(),
            vec![
                PageId::Appearance,
                PageId::ControlCenter,
                PageId::DesktopDock
            ]
        );
        assert_eq!(
            &items[4..15].iter().map(|i| i.id).collect::<Vec<_>>(),
            &[
                "geral",
                "acessibilidade",
                "aparencia",
                "inteligencia",
                "central",
                "ilha",
                "dock",
                "telas",
                "protetor",
                "spotlight",
                "fundo"
            ]
        );
        assert!(items
            .iter()
            .filter(|i| i.page.is_none())
            .all(|i| i.disabled_reason.is_some()));
        assert_eq!(items.last().unwrap().group, 9);
        assert_eq!(
            PageId::from_id("personalizar_dock"),
            Some(PageId::CustomizeDock)
        );
    }
    #[test]
    fn appearance_source_row_sizes_and_leopard_structure_are_distinct() {
        let s = Settings::default();
        let c = all_capabilities();
        let golden = page(PageId::Appearance, &s, Theme::GoldenGate, &c);
        assert_eq!(
            golden.groups[0]
                .rows
                .iter()
                .map(|r| (r.id, r.height))
                .collect::<Vec<_>>(),
            vec![
                ("appearance_source", 85.5),
                ("appearance_preview", 196.0),
                ("vidro_tinta", 36.0)
            ]
        );
        assert!(golden.groups[0].rows[2].gg && golden.groups[0].rows[2].no_line);
        let tahoe = page(PageId::Appearance, &s, Theme::Tahoe, &c);
        assert_eq!(tahoe.groups[0].rows[2].custom, Some(CustomRow::GlassStyle));
        assert_eq!(tahoe.groups[0].rows[2].height, 96.0);
        let sequoia = page(PageId::Appearance, &s, Theme::Sequoia, &c);
        assert_eq!(sequoia.groups[0].rows.len(), 1);
        let leopard = page(PageId::Appearance, &s, Theme::Leopard, &c);
        assert!(!leopard
            .groups
            .iter()
            .flat_map(|g| &g.rows)
            .any(|r| r.custom == Some(CustomRow::AppearanceModes)));
        assert_eq!(find(&leopard, "destaque").kind, Kind::Popup);
    }
    #[test]
    fn desktop_dock_keeps_all_sixteen_source_rows_and_dependency_gates() {
        let mut s = Settings::default();
        let c = all_capabilities();
        let p = page(PageId::DesktopDock, &s, Theme::Tahoe, &c);
        assert_eq!(
            p.groups[0].rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![
                "tamanho",
                "ampliacao",
                "ampliacao_tamanho",
                "dock_posicao",
                "dock_monitor",
                "ocultar",
                "dock_barra_oculto",
                "dock_minimizar_no_icone",
                "animar_abertura",
                "indicadores",
                "dock_previa",
                "dock_previa_tamanho",
                "dock_previa_atraso",
                "limitar_janelas",
                "dock_downloads",
                "personalizar_dock"
            ]
        );
        assert!(!find(&p, "ampliacao_tamanho").enabled);
        assert!(!find(&p, "dock_barra_oculto").enabled);
        assert!(!find(&p, "dock_monitor").enabled);
        let hide = find(&p, "ocultar");
        assert_eq!(hide.options[2].value, "inteligente");
        assert!(!hide.options[2].enabled && hide.options[2].disabled_reason.is_some());
        s.set_value("ampliacao", "1".into());
        s.set_value("ocultar", "1".into());
        let p = page(PageId::DesktopDock, &s, Theme::Tahoe, &c);
        assert!(find(&p, "ampliacao_tamanho").enabled && find(&p, "dock_barra_oculto").enabled);
    }
    #[test]
    fn unimplemented_values_never_become_writable_just_because_they_are_stored() {
        let mut s = Settings::default();
        s.set_value("organizador", "1".into());
        for id in PageId::ALL {
            for group in page(id, &s, Theme::Tahoe, &Capabilities::default()).groups {
                for row in group.rows {
                    if row.key.is_some() && row.kind != Kind::Value {
                        assert!(!row.enabled, "{}", row.id);
                        assert!(row.disabled_reason.is_some(), "{}", row.id);
                    }
                }
            }
        }
    }
    #[test]
    fn transparency_dependencies_override_declared_capabilities() {
        let mut s = Settings::default();
        let mut c = all_capabilities();
        let p = page(PageId::Transparency, &s, Theme::Tahoe, &c);
        assert_eq!(
            p.groups
                .iter()
                .map(|g| g.original_title)
                .collect::<Vec<_>>(),
            vec!["Vidro", "Transparência", "Efeitos", "Desempenho"]
        );
        assert!(find(&p, "vidro_real").enabled);
        assert!(!find(&p, "barra_fundo").enabled);
        c.light_mode_active = true;
        assert!(
            !find(
                &page(PageId::Transparency, &s, Theme::Tahoe, &c),
                "vidro_real"
            )
            .enabled
        );
        s.set_value("reduzir_transparencia", "1".into());
        let p = page(PageId::Transparency, &s, Theme::Tahoe, &c);
        for key in [
            "material",
            "liquid_glass",
            "vidro_real",
            "liquid_refracao",
            "vidro_tinta",
            "barra_fundo",
            "barra_vidro",
            "menu_vidro",
            "vidro_economia",
        ] {
            assert!(!find(&p, key).enabled, "{key}");
        }
        assert!(find(&p, "reduzir_transparencia").enabled);
    }
    #[test]
    fn customize_defaults_and_reset_match_source_narrow_scope() {
        let mut s = Settings::default();
        let c = all_capabilities();
        let p = page(PageId::CustomizeDock, &s, Theme::Tahoe, &c);
        assert_eq!(
            p.groups
                .iter()
                .map(|g| g.original_title)
                .collect::<Vec<_>>(),
            vec![
                "Tamanho e Espaço",
                "Fundo",
                "Itens e Animações",
                "Ícones",
                ""
            ]
        );
        assert_eq!(find(&p, "dock_raio").default, 61.0);
        assert_eq!(find(&p, "dock_opacidade").default, 39.0);
        let legacy = page(PageId::CustomizeDock, &s, Theme::Sequoia, &c);
        assert_eq!(find(&legacy, "dock_raio").default, 43.0);
        assert_eq!(find(&legacy, "dock_opacidade").default, 45.0);
        for key in [
            "dock_finder",
            "dock_downloads",
            "animar_abertura",
            "indicadores",
        ] {
            s.set_value(key, "0".into());
        }
        s.set_value("dock_raio", "90".into());
        restore_dock_defaults(&mut s);
        assert_eq!(s.value("dock_raio", "fallback"), "");
        assert_eq!(s.value("dock_launchpad", "0"), "1");
        for key in [
            "dock_finder",
            "dock_downloads",
            "animar_abertura",
            "indicadores",
        ] {
            assert_eq!(s.value(key, "1"), "0");
        }
    }
    #[test]
    fn search_finds_source_translation_group_detail_and_options() {
        let s = Settings::default();
        let c = Capabilities::default();
        assert!(search("ampliacao", &s, Theme::Tahoe, &c)
            .iter()
            .any(|h| h.row == Some("ampliacao")));
        assert!(search("远离", &s, Theme::Tahoe, &c).is_empty()); // endpoint labels are not promised search fields
        assert!(search("最大化", &s, Theme::Tahoe, &c)
            .iter()
            .any(|h| h.row == Some("dock_folga")));
        assert!(search("Quando uma janela encostar", &s, Theme::Tahoe, &c)
            .iter()
            .any(|h| h.row == Some("ocultar")));
        assert!(search("camera", &s, Theme::Tahoe, &c)
            .iter()
            .any(|h| h.row == Some("barra_privacidade")));
        assert!(search("tamanho espaco", &s, Theme::Tahoe, &c)
            .iter()
            .any(|h| h.page == PageId::CustomizeDock));
        assert!(search(" ", &s, Theme::Tahoe, &c).is_empty());
    }
    #[test]
    fn navigation_branches_and_scroll_use_original_immediate_page_change() {
        let mut n = SettingsNavigation::new(PageId::Appearance);
        n.scroll_by(100.0, 500.0);
        assert!(n.tick_scroll(15.0));
        assert!((n.scroll - 45.0).abs() < 0.001);
        n.navigate(PageId::Transparency);
        assert_eq!(n.scroll, 0.0);
        assert_eq!(n.scroll_target, 0.0);
        assert!(n.back());
        assert_eq!(n.current, PageId::Appearance);
        assert!(n.forward());
        assert_eq!(n.current, PageId::Transparency);
        assert!(n.back());
        n.navigate(PageId::DesktopDock);
        assert!(!n.can_forward());
        n.set_query("图标".into());
        assert_eq!(n.scroll, 0.0);
        n.scroll_by(f32::NAN, 10.0);
        assert_eq!(n.scroll_target, 0.0);
        n.scroll_by(200.0, 50.0);
        assert_eq!(n.scroll_target, 50.0);
        for _ in 0..20 {
            n.tick_scroll(60.0);
        }
        assert_eq!(n.scroll, 50.0);
        assert!(!n.tick_scroll(15.0));
    }
}
