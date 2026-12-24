# Zu Term

Terminal de escritorio para trabajar con agentes, apps y logs en una sola ventana: splits anidados, cabecera compacta con nombre y ruta por split y menú contextual nativo. macOS y Linux.

**Estado:** MVP. Verificado en macOS con pruebas unitarias y arranque real; Linux sin probar.

## Estructura

| Ruta                     | Contenido                                                                             |
| ------------------------ | ------------------------------------------------------------------------------------- |
| `apps/desktop/src`       | UI en Vue 3 + xterm.js, por feature (`src/features/*`)                                |
| `apps/desktop/src-tauri` | Tauri 2 en Rust: PTY por split (`src/pty`), cliente remoto (`src/remote.rs`) y bundle |
| `shell/`                 | integración zsh, bash y fish incluida: informa cwd, comando y agente                  |
| `scripts/`               | arranque/parada en segundo plano, instalación y pruebas de operación                  |
| `docs/`                  | [arquitectura](docs/ARCHITECTURE.md)                                                  |

## Requisitos

- Node 24 (≥ 24.8; `node-24` o `node`) y pnpm 12; Rust con `rustup` (versión fijada en `rust-toolchain.toml`).
- macOS: Xcode Command Line Tools. Linux: [dependencias de Tauri](https://v2.tauri.app/start/prerequisites/#linux) (`webkit2gtk-4.1`, etc.).
- `zsh`, `bash` o `fish` como login shell para la integración automática de carpeta, comando y agente (abajo).

## Inicio rápido

```bash
make up       # instala dependencias y abre la app en modo dev (Vite en 127.0.0.1:17601)
make status   # estado
make logs     # log en vivo
make down     # detiene todo lo iniciado
```

Otros: `make check` (lint, tipos, pruebas, cobertura, build y auditoría), `make test`, `make bundle` (solo genera `.app/.dmg` o `.deb/.AppImage`).

## Instalar

```bash
make install         # compila en release e instala Zu Term
make uninstall       # la desinstala
```

- macOS: copia `Zu Term.app` a `/Applications` (aparece en Launchpad y Spotlight). El `.dmg` queda en `apps/desktop/src-tauri/target/release/bundle/dmg/` para instalar en otro Mac.
- Linux: instala el AppImage en `~/.local/bin/zu-term` con su entrada en el menú de aplicaciones (`~/.local/share/applications/zu-term.desktop`).
- Solo reemplaza una instalación previa si su identificador es `fyi.voza.zuterm`. La app no está firmada: en otro Mac, la primera vez ábrela con clic derecho → Abrir.

## Uso

| Acción                    | macOS                  | Linux                                    | Ratón                                    |
| ------------------------- | ---------------------- | ---------------------------------------- | ---------------------------------------- |
| Dividir a la derecha      | `CMD+D`                | `CTRL+SHIFT+E`                           | clic derecho                             |
| Dividir hacia abajo       | `CMD+SHIFT+D`          | `CTRL+SHIFT+O`                           | clic derecho                             |
| Copiar / pegar            | `CMD+C/V`              | `CTRL+SHIFT+C/V`                         | clic derecho                             |
| Buscar en scrollback      | `CMD+F`                | `CTRL+SHIFT+F`                           | clic derecho                             |
| Limpiar                   | `CMD+K`                | `CTRL+SHIFT+K`                           | clic derecho                             |
| Navegar entre splits      | `CMD+OPT+←↑↓→` / `⌘[]` | `CTRL+SHIFT+←↑↓→` / `CTRL+SHIFT+PgUpDn`  | clic en el split                         |
| Maximizar/restaurar split | `CMD+SHIFT+ENTER`      | `CTRL+SHIFT+ENTER`                       | botón `⤢` en la cabecera                 |
| Tamaño de fuente          | `CMD+` / `CMD-` / `⌘0` | `CTRL+` / `CTRL-` / `CTRL+0`             | controles de fuente en la barra superior |
| Cerrar split              | `CMD+W`                | `CTRL+SHIFT+W`                           | clic derecho o `×` en la cabecera        |
| Cerrar ventana / salir    | `CMD+SHIFT+W` / `⌘Q`   | `CTRL+ALT+W` / `CTRL+SHIFT+Q` / `ALT+F4` | botón cerrar de la ventana               |
| Renombrar split           | —                      | —                                        | doble clic en la cabecera o clic derecho |
| Redimensionar             | —                      | —                                        | arrastrar el borde                       |
| Reorganizar split         | —                      | —                                        | arrastrar la cabecera a otro split       |
| Abrir enlace/archivo      | —                      | —                                        | `Ctrl`+clic sobre una URL o ruta         |

- `Ctrl`+clic (también en macOS, donde sustituye al menú contextual sobre el enlace) abre los archivos de texto UTF-8 existentes (≤ 1 MB, incluidos scripts ejecutables) directo en el editor integrado —saltando a la línea, columna o rango cuando el enlace incluye `:línea[:columna]` o `#L<línea>[C<col>|-L?<fin>]`—. Las URLs `http(s)`, carpetas, binarios y archivos mayores a 1 MB se abren con su app predeterminada; ejecutables binarios, apps e instaladores solo se muestran en Finder (en Linux, se abre su carpeta).
- Al arrastrar la cabecera, soltar en un borde de otro split lo divide en ese lado y soltar en su centro intercambia ambos; la franja junto al borde de la ventana lleva el split a todo ese borde.
- El split nuevo abre en la carpeta del split de origen; cerrar el último cierra la ventana.
- La barra superior incluye botones para dividir a la derecha o hacia abajo; ambos actúan sobre el split activo.
- La barra inferior reserva espacio fuera de la consola y muestra el split activo, ruta, comando/agente, workspace, cantidad de splits y dimensiones reales de la PTY.
- Arrastra la cabecera de un split al borde superior, inferior, izquierdo o derecho de otro para moverlo y cambiar entre orientación horizontal y vertical. Si el borde pertenece al límite de un grupo, se reorganiza el grupo completo; suelta en el centro para intercambiar posiciones. Puedes volver a una cuadrícula equilibrada arrastrando el pane al borde interno correspondiente.
- Cada cabecera tiene botón `⤢` para maximizar/restaurar temporalmente el split y botón `×` para cerrarlo. Si hay un agente o proceso activo en el split (detectado por integración de shell o por grupo de procesos en primer plano de la PTY), pide confirmación antes de cerrarlo.
- La cabecera muestra a la izquierda la ruta actual (clic para abrir el navegador de carpetas y visualizador/editor de archivos con CodeMirror 6 —colorización en vivo, búsqueda/reemplazo, multi-cursor, plegado y detección de conflictos si el archivo cambió en disco al guardar— y vista previa Markdown) y el nombre asignado o el título del programa; a la derecha, el comando activo (`codex`, `claude`, etc.; verde si el agente se inició con ID de sesión, amarillo si no) o un aviso de actividad cuando un split inactivo termina un comando o emite una alerta (`BEL`, OSC 9/99), la rama con el resumen `git status` de su carpeta (clic abre el historial estilo `gitk --all`), el botón `✦ Handoff` cuando existe `.handoff.md` en el proyecto (abre el visualizador formateado en Markdown sin `v-html`) y el botón de carpetas. Cada fila del historial git muestra su diff, con los archivos agrupados por carpeta, y cada commit su mensaje; un merge se compara con su primer padre. Nunca ejecuta herramientas que configure el repositorio (`diff.external`, `textconv`, `fsmonitor`, firmas).
- El botón `WORKSPACE` muestra un punto indicador cuando hay cambios sin guardar respecto al último snapshot. Al cerrar la ventana, el diálogo también lista los agentes o procesos activos que se interrumpirán.
- El botón `ACENTO` alterna rápidamente entre los temas Cian (`#00b7d5`) y Menta (`#00ca91`); la elección se conserva localmente.
- En macOS, el menú contextual del icono de Zu Term en el Dock incluye `Nueva ventana`.

### Workspaces

El menú `WORKSPACE` permite guardar, crear, cambiar y eliminar workspaces. Cada workspace conserva el árbol de splits, proporciones, nombres, títulos, split activo, última carpeta, historial asociado y el agente de cada pane. Los cambios no se guardan solos: el workspace se guarda con `Guardar` del menú, al cambiar a otro workspace o al cerrar la ventana con `Cerrar y guardar workspace`.

Mientras un workspace se está restaurando, el estado global bloquea nuevas selecciones para evitar abrirlo dos veces por clics o eventos concurrentes.

Un workspace solo puede estar abierto en una ventana: otra ventana o instancia no puede abrirlo ni eliminarlo mientras siga abierto, y cada ventana solo puede guardar el workspace que tiene abierto. El backend es el único que escribe `config.json` y aplica cada cambio sobre la versión actual del archivo, así que ninguna ventana sobrescribe los workspaces de otra. Entre instancias se usa un lock del sistema sobre un archivo privado en `~/.config/zu-term/workspace-locks/`, que el sistema libera si Zu Term termina de forma abrupta. Al cerrar o destruir una ventana se liberan sus locks y se terminan sus shells.

Al iniciar Zu Term no se abre ningún workspace automáticamente: aparece una terminal nueva y el workspace se restaura solo cuando lo seleccionas explícitamente en el menú `WORKSPACE`. Cuando una ventana no está realmente activa —pierde el foco, queda oculta o en otro Space, aparece un overlay del sistema en macOS (Mission Control, App Exposé, `Cmd+Tab`, Spotlight, Centro de control, cajón de notificaciones o salvapantallas) o el cursor sale de la ventana sin que estés escribiendo—, muestra un aviso grande y no bloqueante con el nombre de su workspace (o la carpeta/split activo si no hay workspace) para distinguir fácilmente varias ventanas. Puedes activarlo o desactivarlo desde el menú `WORKSPACE` (`Aviso de workspace`; se guarda en `config.json` y se sincroniza entre ventanas).

La configuración se guarda en `~/.config/zu-term/config.json`; los historiales independientes de zsh y bash se guardan en `~/.config/zu-term/history/` y los de fish en su carpeta de datos (`~/.local/share/fish/zu_term_*_history`). Al eliminar un workspace se borran sus historiales y, al arrancar, los que ningún workspace guardado usa y no cambian desde hace 7 días. En la primera ejecución, las claves actuales `zu-term.workspace.v1` y `zu-term.theme` de `localStorage` se importan al archivo. Las claves antiguas `zylo.*` no se migran.

Al cerrar una ventana, Zu Term pregunta si debe guardar el workspace. `Cerrar y guardar workspace` guarda el workspace activo; `Cerrar sin guardar workspace` descarta los cambios desde el último guardado sin eliminar los workspaces guardados.

Los agentes soportados son Codex, Claude Code, Kiro, Muse Code y Antigravity. Solo se restaura un agente ejecutado con un ID explícito y que sea el último comando del pane (cualquier otro comando posterior, como `make install`, lo descarta): el workspace guarda ese ID y al restaurar ejecuta su comando de reanudación. Un agente sin ID no se guarda y su pane se restaura como una shell vacía. Los comandos usados son `codex resume <ID>`, `claude --resume <ID>`, `kiro-cli chat --resume-id <ID>`, `muse resume <ID>` y `agy --conversation <ID>`.

No se guardan procesos activos, comandos arbitrarios ni scrollback: la PTY se crea de nuevo y solo se relanza un agente de una lista permitida con un ID validado. El historial de comandos continúa siendo responsabilidad de la shell, pero cada pane tiene el suyo.

### Integración de shell (zsh, bash y fish)

Se carga sola sin modificar tus dotfiles:

- **`zsh`**: instala `shell/osc7.zsh` en `~/.config/zu-term/shell-integration/zsh/` y lo activa mediante `ZDOTDIR`, cargando tu `ZDOTDIR`, `.zshenv`, `.zprofile`, `.zshrc`, `.zlogin` y `.zlogout` como siempre (con tu `ZDOTDIR` puesto mientras se cargan). Después `ZDOTDIR` sigue apuntando a esa carpeta para que los `zsh -c` hijos pasen por el registro de comandos; `source $ZDOTDIR/.zshrc` recarga tu configuración.
- **`bash`**: instala `shell/zu-term.bash` y un wrapper en `~/.config/zu-term/shell-integration/bash/` pasado vía `--rcfile`, cargando `/etc/profile` y tu perfil de login (o `~/.bashrc` si no tienes perfil), como una shell de login, antes de registrar sus hooks: en las listas de bash-preexec si está cargado o, si no, delante de `PROMPT_COMMAND` y del trap `DEBUG` que ya tengas, sin reemplazarlos.
- **`fish`**: instala `shell/zu-term.fish` bajo `~/.config/zu-term/shell-integration/fish/fish/vendor_conf.d/` y lo expone vía `XDG_DATA_DIRS` (restaurando inmediatamente el `XDG_DATA_DIRS` original).

Si `~/.zshrc` lanza otra shell mediante un wrapper (p. ej. `kiro-cli-term`), esa shell interna no hereda la integración. En ese caso, cárgala desde `~/.zshrc`:

```zsh
[[ -n "$ZU_TERM_TERMINAL" && -r ~/.config/zu-term/shell-integration/zsh/zu-term.zsh ]] &&
  source ~/.config/zu-term/shell-integration/zsh/zu-term.zsh
```

Comprueba que funciona con `cd /tmp` seguido de un split: el nuevo split debe iniciar en `/tmp`.

### Registro de comandos y diagnóstico

Zu Term guarda en `~/.config/zu-term/logs/commands.jsonl` (0600, rotado a 5 MiB, copia anterior borrada a los 7 días) lo que se ejecuta en cada terminal, con el agente que lo lanzó:

- **Exacto** (`"source": "shell"`): cada `zsh -c` y `bash -c` hijo, que es como los agentes ejecutan comandos, se registra antes de correr mediante `.zshenv` y `BASH_ENV` (se respeta el `BASH_ENV` que ya tengas).
- **Detectado** (`"source": "process"`): un escaneo del árbol de procesos de cada terminal cada 250 ms (≈0,2 % de un núcleo) añade lo que no pasa por esas shells, como `/bin/sh -c` o ejecuciones directas; los comandos de menos de ~200 ms pueden no aparecer.

Cada comando se evalúa con reglas deterministas (aviso, peligroso o crítico): borrados recursivos fuera del proyecto o de `/` y del home, `curl … | sh`, código ofuscado en base64, escritura directa a discos, `git push --force`, `reset --hard`/`clean -f`, `--no-verify`, lectura de llaves y credenciales, `DROP`/`TRUNCATE`/`prisma migrate reset`, `sudo`, cambios de arranque (`crontab`, `launchctl`, `~/.zshrc`, `authorized_keys`), desactivar protecciones del sistema (los hooks de git solo cuentan en subcomandos que los ejecutan, como `commit` o `push`) y borrar el historial. Un `.env` solo avisa cuando se lee: comprobar que existe, crearlo desde `.env.example` o pasarlo con `--env-file` no cuenta. Una excepción: el propio proceso del agente leyendo su sesión del llavero (Claude Code: `Claude Code-credentials`; Antigravity: `gemini` con la cuenta `antigravity`) queda como «Permitido» y no se envía al modelo; el mismo comando lanzado desde una shell o herramienta sigue alertando. El modo interactivo del llavero (`security -i` o `-p`) está prohibido porque sus órdenes llegan por stdin y no se pueden revisar: Zu Term termina el proceso (SIGTERM) en cuanto lo ve en uno de sus terminales, tras confirmar que sigue siendo el mismo, y lo marca como «Bloqueado»; no se puede permitir. La revisión es cada 250 ms, así que algo que termine antes solo queda registrado como crítico. Cada split tiene a la derecha de su cabecera iconos de cuota del agente (anillo con el consumo), handoff (si existe `.handoff.md`) y vigilante (escudo siempre visible). Lo peligroso y lo crítico enciende el escudo con el número de alertas (también en el split activo) y, con el acceso remoto conectado, envía un push genérico sin el comando. **COMANDOS** en la barra de estado (con el número de alertas sin revisar) abre un dashboard de la ventana; **Actividad del split…** (menú contextual o clic en el escudo) lo abre para ese split. Muestra un resumen por nivel y filas compactas (hora, nivel, split, agente y comando); un clic despliega el detalle completo. Por defecto lista solo peligrosos y avisos; **Ver todos** muestra el resto. Desde el detalle de un comando marcado, **Permitir esta regla** la acepta, por defecto solo para ese agente y esa carpeta (con sus subcarpetas) y, opcionalmente, solo para ese comando exacto; el veredicto del modelo solo se permite por comando exacto. Las demás reglas que rompa el mismo comando siguen alertando. La lista (máximo 500, en `~/.config/zu-term/command-allowlist.json`, permisos 0600) se revisa y se quita en **Permitidos** del mismo dashboard, y los cambios se aplican también a los comandos ya listados.

Opcionalmente, un modelo de decisión con API SystemOne da una segunda opinión sobre lo que las reglas no marcaron como crítico. Se configura con **VIGILANTE** en la barra de estado (o **Modelo…** en Actividad): proveedor (Cloudflare Workers AI, AMD Radeon Cloud, Ollama local, TypeSafe Jev u otro endpoint `https`/`http` local), modelo, token, límite diario y si debe usarse; **Probar** envía `rm -rf ~/` con lo guardado. Los cambios aplican al guardar, sin reiniciar. La configuración vive en `~/.config/zu-term/command-classifier.json` (`0600`); el token nunca vuelve a la interfaz y no se reutiliza si cambias de proveedor o de URL.

Solo se envía el comando ya censurado, la carpeta (con el home como `~`), el agente y el origen. El modelo solo sube el riesgo (motivo `Clef: peligroso (83 %)`), nunca baja el de las reglas. Los comandos repetidos se resuelven en caché sin contar para el límite diario. Si el servicio pide esperar (HTTP 429, respetando `Retry-After`) o falla de forma pasajera, los comandos quedan en cola (hasta 1024) y se reintentan tras una pausa creciente de 15 s a 5 min; los intentos fallidos no cuentan para el límite y la espera por 429 no se muestra como error. Cada veredicto se anota en `commands.jsonl` (`verdictFor`), y los errores en `zu-term.log` y en el indicador.

Los secretos se censuran antes de escribir (variables sensibles, `--password`/`--token`, cabeceras `Authorization`, credenciales en URLs, tokens con formato conocido y cadenas aleatorias largas); la salida de los comandos nunca se registra. Errores, avisos y ventanas sin respuesta van a `~/.config/zu-term/logs/zu-term.log` (botón **Log** de la barra de estado).

### Avisos por Telegram

**TELEGRAM** en la barra de estado configura un bot propio que te escribe cuando un agente termina su turno y queda esperando tu respuesta. Necesita tres pasos: el token del bot (creado con `@BotFather`), **Vincular** después de escribirle `/start` (se toma el último `/start` de un chat privado y se confirma en ese chat) y **Activar** el hook `Stop` de Claude Code (`~/.claude/settings.json`) o Antigravity (`~/.gemini/config/hooks.json`). Cada hook anota el fin de turno en un spool privado bajo `~/.config/zu-term/telegram/` (y también se acepta la secuencia OSC 1337 `ZuTermTurn=` por PTY); fuera de Zu Term no hacen nada, siempre salen con 0 y **Quitar** borra solo el suyo.

El aviso solo se envía si ese split tiene detectado ese mismo agente. Dice qué agente terminó, el workspace y el nombre o la carpeta del split; nunca comandos, salida ni el título del terminal, que los agentes usan para el tema de la conversación. Se envía como texto plano, como mucho uno cada 10 s por split y 20 por minuto en total, y solo con Zu Term abierto. Token y chat se guardan en `~/.config/zu-term/telegram.json` (`0600`); el token nunca vuelve a la interfaz ni aparece en los errores. Los mensajes pasan por los servidores de Telegram sin cifrado de extremo a extremo.

### Control remoto

**Remoto** conecta el escritorio a un relay compatible para seguir y controlar los splits desde el celular. El servidor relay y la app móvil no forman parte de este repositorio, y la app no trae ningún relay predeterminado: sin URL y token de dispositivo, no se conecta a nada.

- Conexión saliente por WSS con un token de dispositivo; no abre puertos locales.
- Cifrado de extremo a extremo: identidad P-256 del equipo en `~/.config/zu-term/remote-identity.key` (`0600`), verificación mutua por huella, claves nuevas por stream y sentido (ECDH + HKDF-SHA256) y `AES-256-GCM` con contador estricto. El relay no puede leer ni escribir en las terminales.
- El relay sí ve metadatos: nombres de equipos y workspaces, títulos, carpetas, ramas, comandos y agentes de cada split, alertas, tamaños y cuándo hay actividad.
- Mientras está conectado, cada PTY guarda en memoria hasta 128 KiB de salida para el snapshot. **Evitar suspensión** mantiene despierto el equipo (`caffeinate` en macOS, `systemd-inhibit` en Linux).

### Telemetría

`TELEMETRÍA` en amarillo en la barra de estado avisa que las herramientas de la terminal pueden enviar telemetría; un clic la bloquea (se guarda en `config.json` y aplica a todas las ventanas). Desde entonces cada split nuevo arranca con las variables de exclusión de [`telemetry.rs`](apps/desktop/src-tauri/src/telemetry.rs) (`DO_NOT_TRACK`, Claude Code, Homebrew, Next.js, Vercel, .NET, etc.); los splits ya abiertos conservan su entorno y tus dotfiles pueden sobrescribirlas.

## Seguridad

- La UI solo tiene los permisos que invoca, incluidos los comandos propios declarados en `build.rs` ([capabilities](apps/desktop/src-tauri/capabilities/default.json)); CSP sin orígenes externos.
- El backend valida tamaño de terminal, tamaño de escritura (≤ 1 MiB) y carpeta inicial (absoluta y existente; si no, el home). Cada PTY y cada lock pertenecen a la ventana que los creó, según su etiqueta de Tauri y no según un valor del cliente.
- La entrada de cada PTY pasa por una cola acotada en su propio hilo: un proceso que no lee rechaza la escritura sin bloquear la UI ni otros panes.
- Un enlace solo abre URLs `http(s)` o rutas existentes, sin shell (`/usr/bin/open` o `xdg-open`), y nunca ejecuta: lo que podría correr código al abrirse se muestra en el gestor de archivos.
- `config.json` se reemplaza de forma atómica y los archivos privados se crean con permisos `0600`.
- Dependencias JavaScript con versión exacta, lockfiles versionados y `minimumReleaseAge` de 2 días.

## Limitaciones conocidas

- La validación de la ventana Tauri (menú, portapapeles, diálogo, renombrado, redimensionado y reorganización por drag-and-drop) sigue requiriendo una comprobación manual.
- Linux se comprueba en CI mediante el bundle, pero aún no tiene validación interactiva de la ventana.
- La aplicación no está firmada ni notarizada para distribución externa.
- El menú del Dock y la restauración de workspaces requieren validación manual en una ventana Tauri real; la cobertura automatizada prueba la lógica y la validación de datos.

## Licencia

[MIT](LICENSE).
