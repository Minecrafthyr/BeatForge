use super::style::Tip;

pub(super) const TIP_DIFFICULTY: Tip = Tip::new("难度", "拖动难度会按预设重新生成整套分析参数；仍可逐项手动覆盖。", "5");
pub(super) const TIP_CHANNELS: Tip = Tip::new("声道合并", "把源声道按轮询合并成 1–8 个分析声道；立体声可保持左右分离。", "2");
pub(super) const TIP_LANES: Tip = Tip::new("每声道列数", "每个分析声道生成的列数；总列数上限为 8。", "2");
pub(super) const TIP_GAIN_BANDS: Tip = Tip::new("倍率频段", "该频段的频谱通量按倍率计入谱面强度，可叠加多段。", "25–120 / 120–500 / 500–2k / 2k–12k Hz");
pub(super) const TIP_GATE_BANDS: Tip = Tip::new("阈值频段", "只有该频段平均能量超过阈值才放行起音，用来压制持续噪声。默认阈值在可听频段上按对数频率均匀分布，难度会整体调整这条阈值曲线。", "8 个频段，阈值随频率均匀升高");
pub(super) const TIP_NOTE_DISTRIBUTION: Tip = Tip::new("音符分布", "同时移动“经过 / 打击 / 长按”的强度阈值：越靠左越容易落成经过音符，越靠右越多打击与长按。难度会给出默认值，手动拖动后可单独覆盖。", "0.40");
pub(super) const TIP_TINT: Tip = Tip::new("界面颜色", "面板、卡片与按键提示使用的整体色调。", "#B8D6FF");
pub(super) const TIP_PANEL_ALPHA: Tip = Tip::new("面板不透明度", "开始、设置、暂停与结算面板的填充程度；100% 时完全不透明。", "50%");
pub(super) const TIP_LANE_ALPHA: Tip = Tip::new("音符列不透明度", "游玩时每列背景的填充程度；100% 时完全不透明。", "16%");
pub(super) const TIP_BACKDROP: Tip = Tip::new("底色叠加", "在背景图或视频之上铺一层对应色调的暗色；100% 时完全不透明。提高它可以压暗视频背景。", "0%");
pub(super) const TIP_TEXT_CONTRAST: Tip = Tip::new("文字对比度", "无 / 阴影 / 背景；同时作用于开始界面、设置界面与游玩 HUD。阴影与背景会加深面板底板，游玩 HUD 的阴影不占空间。", "阴影");
pub(super) const TIP_TEXT_BG_ALPHA: Tip = Tip::new("文字底色强度", "“背景”对比度模式下文字底板的浓度，也决定菜单面板的加深程度。", "0.38");
pub(super) const TIP_BACKGROUND_PATH: Tip = Tip::new("背景", "图片、GIF 或视频的路径。任意分辨率都会按原始比例适配；默认是内置背景图；清空后窗口完全透明。输入框失去焦点后立即生效。", "assets/backgrounds/default.jpg");
pub(super) const TIP_BACKGROUND_FIT: Tip = Tip::new("画面适配", "铺满会放大并裁剪画面以填满窗口；完整显示会保留整个画面，多余区域使用黑边。", "铺满");
pub(super) const TIP_VIDEO_RESOLUTION: Tip = Tip::new("最大解码分辨率", "背景图、动图和视频都按此上限等比解码。屏幕大小跟随当前显示器，原始分辨率最清晰但更占内存与解码时间。", "屏幕大小");
pub(super) const TIP_RATE: Tip = Tip::new("倍速", "音频、谱面时钟与视频共用的播放倍率，0.5×–2.0×；保持音调不变。暂停中无法改变。", "1.00");
pub(super) const TIP_LENIENCY_MULT: Tip = Tip::new("宽容度倍率", "对完美 / 良好 / 偏移三种判定窗口统一缩放。", "1.00");
pub(super) const TIP_NOTE_SPEED_MULT: Tip = Tip::new("音符流速倍率", "只改变视觉下落速度，不改变判定时间。", "1.00");
pub(super) const TIP_NOTE_SIZE: Tip = Tip::new("音符大小倍率", "统一缩放全部音符贴图与长按圆柱。", "1.00");
pub(super) const TIP_MEDIA: Tip = Tip::new("媒体", "拖入音频或视频文件，或浏览选择；内置演示会合成一段可玩的示例曲目。", "内置演示");
pub(super) const TIP_RECENT: Tip = Tip::new("切换曲目", "列出最近打开过的曲目及其谱面记录，可切换回之前的曲目。每行可打开、查看详情或删除谱面资料；文件路径在曲目信息页修改。文件不存在时会报错且不改变当前曲目，文件内容变化时会新增一条记录。", "空");
pub(super) const TIP_NOTES: Tip = Tip::new("音符类型", "经过 = 按住或刚按过即可，无需专门按下 · 打击 = 按下 · 长按 = 按住到尾。", "—");
pub(super) const TIP_HIT_OFFSET: Tip = Tip::new("命中偏移", "只平移判定时刻，不移动音符；正值判定更晚，适合声音比画面慢。结算的平均偏移可用来校准这个值。", "0 ms");
pub(super) const TIP_VOLUME: Tip = Tip::new("音量", "歌曲整体音量倍率；0 为静音，2.0 为两倍。修改会立即应用到当前歌曲，并与命中音效音量相乘。", "1.00");
pub(super) const TIP_AUTO_VOLUME: Tip = Tip::new("音量均衡", "按整轨短时响度的中位数归一整体响度，并按峰值留出余量，避免不同曲目音量差异过大。修改会立即应用到当前歌曲。", "开");
pub(super) const TIP_EFFECT: Tip = Tip::new("命中特效", "命中时在判定线播放的闪光样式。", "光晕");
pub(super) const TIP_HIT_SOUND_VOLUME: Tip = Tip::new("打击音效总音量", "所有反馈音的总音量；0% 为关闭，100% 为默认，200% 为两倍。实际音量还会与歌曲音量和下方的“每类音量”相乘。", "100%");
pub(super) const TIP_SOUND_STYLE: Tip = Tip::new("音效风格", "同时切换打击与经过音符的音色；每个风格都有一记完整的打击音和更短更轻的经过音。点击风格即可试听打击音。", "清脆");
pub(super) const TIP_NOTE_SOUNDS: Tip = Tip::new(
  "音符音效",
  "按音符类型分别指定打击音：经过、打击、长按各自可以选择内置风格或一个音频文件。未指定的类型跟随“音效风格”。点击“试听”会播放该类型当前的音效；音效文件支持常见格式（WAV / FLAC / OGG / MP3 / M4A），最长保留 10 秒，会先混合为单声道再播放。",
  "全部跟随“音效风格”",
);
pub(super) const TIP_NOTE_VOLUMES: Tip = Tip::new("每类音量", "经过、打击、长按各自的音量倍率；在“打击音效音量”的基础上再缩放。某一类设为 0% 只会关闭该类，100% 为默认，200% 为两倍。", "100%");
pub(super) const TIP_SOUND_PATH: Tip = Tip::new("音效文件", "该音符类型播放的音频文件路径；输入框失去焦点后立即生效。文件无法读取或解码时会显示原因，并改用“音效风格”对应的声音。", "留空 = 内置风格");
pub(super) const TIP_SHOW_FPS: Tip = Tip::new("显示 FPS", "在游玩界面右下角显示实时帧率。", "关");
pub(super) const TIP_DISABLE_VIDEO: Tip = Tip::new("禁用视频", "视频只作为背景；关闭后仍会从视频音轨生成谱面。下次开始游玩时生效。", "关");
pub(super) const TIP_AUTOPLAY: Tip = Tip::new("自动演示", "全部音符自动判定为完美，用来预览谱面；演示的成绩不记入游玩历史，也不参与最佳成绩。", "关");
pub(super) const TIP_LOOP_SONG: Tip = Tip::new("单曲循环", "一曲结束后自动重开同一首曲目。结算界面会停留几秒，可在结算界面或设置中随时关闭；窗口在后台时也会继续计时并自动重开。", "关");
pub(super) const TIP_RESTART_THRESHOLD: Tip = Tip::new("失误重开", "出现低于所选等级的判定时立即从曲目开头重开，本次游玩不记入历史。完美 = 出现良好及以下就重开；良好 = 出现偏移或错过就重开；偏移 = 出现错过就重开。", "关闭");
pub(super) const TIP_BACKGROUND_PAUSE: Tip = Tip::new("后台暂停", "窗口失去焦点、被遮挡或最小化时自动暂停歌曲。关闭后切到后台仍会继续游戏；无论此选项如何，后台都不会渲染画面。", "关");
pub(super) const TIP_BACKGROUND_HIT_SOUNDS: Tip = Tip::new("后台打击音效", "窗口被遮挡或最小化时继续播放打击与经过音效。关闭时后台静音，回到前台也不会补播错过的音效。失去焦点不算后台，无论此选项如何都会正常发声。", "关");
pub(super) const TIP_BACKGROUND_VIDEO_PRELOAD: Tip = Tip::new("后台视频预加载", "窗口被遮挡或最小化时继续解码背景视频，回到前台时画面立即接上，无需重新定位。关闭后后台不再缓冲视频，回到前台时从当前进度重新定位，更省 CPU 与内存。", "开");
pub(super) const TIP_FADE_INFO: Tip = Tip::new("开始后淡出信息", "歌曲开始 4 秒后淡出曲目与按键提示。", "开");
pub(super) const TIP_KEY_LABELS: Tip = Tip::new("显示按键提示", "在判定线下方显示每列绑定的按键。", "开");
pub(super) const TIP_TOP_INFO: Tip = Tip::new("显示右上角信息", "在右上角显示曲名、难度与按键。", "开");
pub(super) const TIP_HIT_NAMES: Tip = Tip::new("显示命中名称", "命中时在判定线右侧显示“完美 / 良好 / 偏移 / 错过”。", "开");
pub(super) const TIP_NOTE_TYPE_COLOR: Tip = Tip::new("音符类型颜色", "为经过、打击或长按设置颜色：可跟随各列的音符颜色、统一为一种纯色，或按列逐列覆盖。", "跟随列颜色");
pub(super) const TIP_LANE_STYLE: Tip = Tip::new("背景样式", "音符列背景使用实心柱形或细线形。", "柱形");
pub(super) const TIP_LANE_BG_COLOR: Tip = Tip::new("背景颜色", "音符列底色的来源；每列可单独设置，也可勾选“纯色”让所有列共用一种颜色。", "自动渐变");
pub(super) const TIP_LANE_NOTE_COLOR: Tip = Tip::new("音符颜色", "该列音符的基础颜色；类型颜色设为“跟随列颜色”时使用。每列可单独设置，也可设为纯色。", "自动渐变");
pub(super) const TIP_LANE_KEY_COLOR: Tip = Tip::new("按键提示颜色", "判定线下方的键位提示颜色；每列可单独设置，也可设为纯色。", "自动渐变");
pub(super) const TIP_LANE_SOLID: Tip = Tip::new("纯色", "勾选后该类别不再使用逐列渐变或逐列颜色，所有列共用右侧选中的一种颜色。", "关");
pub(super) const TIP_LANE_KEY: Tip = Tip::new("关联键位", "点击后按下一个键，即可把它绑定到该列；Esc 取消。", "F / J | D / F / J / K …");
pub(super) const TIP_FPS_LIMIT: Tip = Tip::new("帧率上限", "每秒渲染的帧数。", "垂直同步");
pub(super) const TIP_HARDWARE_DECODE: Tip = Tip::new("硬件解码", "使用GPU硬解加速视频渲染。", "开");
pub(super) const TIP_RESET: Tip = Tip::new("重置所有选项", "恢复分析、外观、玩法、判定、音符列与键位关联的全部默认值；会再确认一次。谱面设置与游玩历史不会删除。", "—");
pub(super) const TIP_CHART_NAME: Tip = Tip::new("谱面设置名称", "保存或覆盖谱面设置时使用的名称；新建时按索引默认命名为“谱面设置 N”，可随意修改。", "谱面设置 1");
pub(super) const TIP_SONG_NAME: Tip = Tip::new("谱面名称", "曲目本身的显示名称，独立于文件名与路径；用于开始界面、切换曲目列表与游玩 HUD。", "媒体标题");
pub(super) const TIP_CHART_PATH: Tip = Tip::new("文件路径", "该谱面记录的媒体文件路径，可手动修改；切换曲目中的“打开”会使用修改后的路径。", "媒体文件路径");
pub(super) const TIP_CHART_LIST: Tip =
  Tip::new("谱面设置", "保存当前的分析（难度、声道、频段）与音符列（样式、列颜色、音符类型颜色、键位）配置；默认谱面不会写入列表，列表为空即表示只使用默认谱面。谱面设置未包含的选项切换到该来源时会回退到默认谱面。名称可随时修改。", "默认谱面");
pub(super) const TIP_CHART_INFO: Tip = Tip::new("曲目信息", "查看一曲的谱面名称、文件路径、已保存谱面设置与游玩历史；默认谱面不会写入列表。", "—");
pub(super) const TIP_HISTORY: Tip = Tip::new("游玩历史", "每次结算都会记录在这里，按时间倒序显示等级、分数、准确率与判定分布；自动演示不计入。", "空");
pub(super) const TIP_CLEAR_HISTORY: Tip = Tip::new("清除历史记录", "删除这首曲目的全部游玩记录，最佳成绩与统计随之清空；会再确认一次。谱面设置与媒体文件不会删除。", "—");
pub(super) const TIP_CONTINUE: Tip = Tip::new("继续", "继续后会先倒计时，期间时钟与音频保持暂停。", "—");
pub(super) const TIP_START: Tip = Tip::new("开始游玩", "载入当前谱面并开始游戏；游戏中按 Esc 暂停。", "—");
