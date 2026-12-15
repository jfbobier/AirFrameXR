# Translation glossary and style (2.0.2)

The words AirFrameXR's window uses, in each language, so that one thing has one name everywhere. Translators extend it; a change here is a
find-and-replace in that language's `Strings.<culture>.resx` plus `i18n.py check` and `i18n.py widths` (docs/TRANSLATING.md).

**Length rule (owner, 2026-12-12):** the window must look the same in every language. A text of kind `ui` (one line in a fixed place) must not be
wider than its English; a text of kind `wrap` must not take more lines; `free` texts (titles, message boxes, tool tips) are sized by Windows.
`i18n.py widths <culture>` measures each text the way the window draws it. When the natural word is too wide, prefer, in this order: the shorter
word gamers actually use (often the English loanword), a shorter construction, a standard abbreviation. Never cut meaning a person needs.

## Style per language

| | zh-Hans | fr | es | it | ru | pt (Brazilian wording) |
|---|---|---|---|---|---|---|
| Address the user | no pronoun when avoidable, else 你 | vous | tú | tu | вы (lower case) | você |
| Buttons, menu items | verb (保存) | infinitive (Enregistrer) | infinitive (Guardar) | imperative (Salva) | infinitive (Сохранить) | infinitive (Salvar) |
| Punctuation | full-width ，。：；？！（） in Chinese text; a space between Chinese and Latin words or digits | no-break space (U+00A0) before : ; ? ! | ¿ ¡ | | | |
| Quotes | “ ” | « » with no-break spaces, or the English quotes kept | « » or " " | « » or " " | « » | " " |

Everywhere: keep `{0}` `{1}` placeholders (their order may change), the line breaks, leading/trailing spaces, and these as they are: AirFrameXR,
NVIDIA, NVENC, RTX, ALVR, UEVR, OpenXR, OpenVR, OpenComposite, SteamVR, Apple Vision Pro, Vision Pro, Meta Quest, Quest, VB-CABLE, DLSS, RIFE,
HEVC, UDP/TCP, fps, Hz, ms, Mbps, px, %, file names (`airframexr.json`, `session.base.json`, `AirFrameXR.log`), settings keys (`video.split_encode`),
key names (End, Home, Pause, F9, Ctrl+Alt+R, Insert, F11), colours (#00FF00). A text naming another part of the window (a page, a section, a button)
uses that part's translation: look the English label up in Strings.resx and use the same words.

## Terms

| English | zh-Hans | fr | es | it | ru | pt |
|---|---|---|---|---|---|---|
| Streamer (the page / the program) | 串流 (page) / 串流器 (the program, in sentences) | Streamer | Streamer | Streamer | Стример | Streamer |
| Statistics (page) | 统计 | Statistiques (Stats if tight) | Estadísticas (Stats if tight) | Statistiche (Stats if tight) | Статистика | Estatísticas (Stats if tight) |
| Settings (page) | 设置 | Options | Ajustes | Opzioni | Настройки | Ajustes |
| Advanced (page) | 高级 | Avancé | Avanzado | Avanzate | Эксперт (the header has no room for Расширенные; Help there is «?») | Avançado |
| headset | 头显 | casque | visor | visore | шлем | headset |
| the headset app | 头显应用 | l'appli du casque | la app del visor | l'app del visore | приложение на шлеме | o app do headset |
| pair, pairing | 配对 | associer, association | vincular, vinculación | associare, associazione | подключить, сопряжение | parear, pareamento |
| stream (the video) | 串流 | flux | transmisión (stream if tight) | stream | поток | transmissão (stream if tight) |
| streaming | 串流 | streaming | streaming | streaming | трансляция | streaming |
| frame generation | 帧生成 | génération d'images | generación de fotogramas | generazione frame | генерация кадров | geração de quadros |
| frame, frames | 帧 | image(s) | fotograma(s) | frame | кадр(ы) | quadro(s) |
| foveation, foveated | 注视点编码, 注视点 | fovéation, fovéal | foveación, foveado | foveazione, foveato | фовеация, фовеальный | foveação, foveado |
| full frame | 全帧 | image complète | imagen completa | frame intero | полный кадр | quadro inteiro |
| split encoding | 分片编码 | encodage scindé | codificación dividida | codifica divisa | раздельное кодирование | codificação dividida |
| encoder, encoding | 编码器, 编码 | encodeur, encodage | codificador, codificación | encoder, codifica | кодировщик, кодирование | codificador, codificação |
| bitrate | 码率 | débit | bitrate | bitrate | битрейт | bitrate |
| refresh rate | 刷新率 | fréquence | frecuencia | frequenza | частота | frequência |
| resolution per eye | 单眼分辨率 | résolution par œil | resolución por ojo | risoluzione per occhio | разрешение на глаз | resolução por olho |
| field of view (FOV) | 视场角 (FOV) | champ de vision (FOV) | campo de visión (FOV) | campo visivo (FOV) | поле зрения (FOV) | campo de visão (FOV) |
| restriction (of the FOV) | 限制 | restriction | restricción | restrizione | ограничение | restrição |
| calibration, calibrate | 校准 | calibrage, calibrer | calibración, calibrar | calibrazione, calibrare | калибровка, откалибровать | calibração, calibrar |
| passthrough, chroma-key | 透视, 色键 | passthrough, chroma key | passthrough, croma | passthrough, chroma key | passthrough, хромакей | passthrough, chroma key |
| key colour | 键控色 | couleur clé | color clave | colore chiave | цвет ключа | cor-chave |
| idle screen | 待机画面 | écran d'attente | pantalla de espera | schermata di attesa | экран ожидания | tela de espera |
| desktop mirror | 桌面镜像 | miroir du bureau | espejo del escritorio | specchio del desktop | зеркало рабочего стола | espelho da área de trabalho |
| recenter | 重置朝向 | recentrer | recentrar | ricentrare | центрировать | recentralizar |
| controllers | 手柄 | manettes | mandos | controller | контроллеры | controles |
| haptics | 震动反馈 | vibrations | vibración | vibrazione | вибрация | vibração |
| power plan | 电源计划 | mode d'alimentation | plan de energía | combinazione risparmio energia | схема электропитания | plano de energia |
| latency | 延迟 | latence | latencia | latenza | задержка | latência |
| frame pacing | 帧节奏 | cadence d'images | ritmo de fotogramas | cadenza dei frame | равномерность кадров | ritmo de quadros |
| game | 游戏 | jeu | juego | gioco | игра | jogo |
| mod | 模组 | mod | mod | mod | мод | mod |
| VR guard (the feature) | VR 守护 | garde VR | guardián VR | guardia VR | VR-страж | guarda VR |
| setup wizard | 设置向导 | assistant de configuration | asistente de configuración | configurazione guidata | мастер настройки | assistente de configuração |
| benchmark | 基准测试 | benchmark | benchmark | benchmark | бенчмарк | benchmark |
| diagnostics | 诊断 | diagnostic | diagnóstico | diagnostica | диагностика | diagnóstico |
| suggestions | 建议 | conseils | sugerencias | suggerimenti | советы | sugestões |
| log, logs | 日志 | journal, journaux | registro | log | журнал | log |
| debug | 调试 | débogage | depuración | debug | отладка | depuração |
| profile | 配置文件 | profil | perfil | profilo | профиль | perfil |
| Encoding and foveation (Settings section, 2.0.3) | 编码与注视点 | Encodage et fovéation | Codificación y foveación | Codifica e foveazione | Кодирование и фовеация | Codificação e foveação |
| Foveation (its row) | 注视点 | Fovéation | Foveación | Foveazione | Фовеация | Foveação |
| Full frame with QP map (a Foveation choice) | 全帧 + QP 图 | Image complète + carte QP | Imagen completa + mapa QP | Frame intero con mappa QP | Полный кадр + карта QP | Quadro inteiro + mapa QP |
| Full frame (a Foveation choice: as rendered) | 全帧 | Image complète | Imagen completa | Frame intero | Полный кадр | Quadro inteiro |
| Codec (its row) | 编解码器 | Codec | Códec | Codec | Кодек | Codec |
| OpenXR runtime | OpenXR 运行时 | runtime OpenXR | runtime de OpenXR | runtime OpenXR | среда выполнения OpenXR | runtime OpenXR |
| firewall | 防火墙 | pare-feu | firewall | firewall | брандмауэр | firewall |
| audio, microphone, speakers | 音频, 麦克风, 扬声器 | audio, micro, haut-parleurs | audio, micrófono, altavoces | audio, microfono, altoparlanti | звук, микрофон, динамики | áudio, microfone, alto-falantes |
| virtual cable | 虚拟声卡 | câble virtuel | cable virtual | cavo virtuale | виртуальный кабель | cabo virtual |
| Save | 保存 | Enregistrer | Guardar | Salva | Сохранить | Salvar |
| Apply | 应用 | Appliquer | Aplicar | Applica | Применить | Aplicar |
| Cancel | 取消 | Annuler | Cancelar | Annulla | Отмена | Cancelar |
| Close | 关闭 | Fermer | Cerrar | Chiudi | Закрыть | Fechar |
| Back, Next | 上一步, 下一步 | Retour, Suivant | Atrás, Siguiente | Indietro, Avanti | Назад, Далее | Voltar, Avançar |
| Continue | 继续 | Continuer | Continuar | Continua | Продолжить | Continuar |
| Start, Stop | 开始, 停止 | Démarrer, Arrêter | Iniciar, Detener | Avvia, Ferma | Запустить, Стоп | Iniciar, Parar |
| Retry | 重试 | Réessayer | Reintentar | Riprova | Повторить | Tentar de novo |
| Automatic, Manual | 自动, 手动 | Auto, Manuel | Automático, Manual | Automatico, Manuale | Авто, Вручную | Automático, Manual |
| Recommended, Default | 推荐, 默认 | Recommandé, Par défaut | Recomendado, Predeterminado | Consigliato, Predefinito | Рекомендуется, По умолчанию | Recomendado, Padrão |
| on, off | 开, 关 | activé, désactivé | activado, desactivado | attivo, disattivo | вкл., выкл. | ligado, desligado |
| Yes, No | 是, 否 | Oui, Non | Sí, No | Sì, No | Да, Нет | Sim, Não |

The Chinese starting point includes the table of Hally Chou's Chinese launcher for 1.5 (github.com/hallychou/AirFrameXR-Chinese-Launcher,
`tools/localizer/zh-CN.json`, MIT): its words were reused where the English is unchanged.
