# Decisiones aplazadas

Hallazgos de severidad baja de la auditoría de seguridad del 2026-12-26 (commit `a6b33a9`, informe local
`.scratch/audit/run-1/FINAL-REPORT.md`, no versionado). Los altos y medios se corrigieron en `8b077b1`, `2f288d4`,
`8548335`, `0b6d755` y `557c829`.

## D-1. ¿Cómo cerrar los huecos del vigilante de comandos?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** sin cambios en `command_log/` (`spool.rs`, `tracker.rs`, `rules.rs`, `mod.rs`) ni en
  `pty/shell_integration.rs`. Huecos: una entrada de la allowlist sin comando aparta todo el comando del clasificador
  (X-ed87ec5ce5); `security -i` se detecta solo por argv[0] y no se revisa tras un `exec` (F-1525a21bc3, X-780a056fd9);
  los separadores 0x1E/0x1F del spool no se escapan en el registro ni en los hooks `zsh -c`/`bash -c` (F-6c7d43468e,
  F-3d48b52121); solo se juzgan los primeros 16 KiB (F-8162741df4); un registro de hook oculta los descendientes
  escaneados y la exención de credenciales propias confía en etiquetas de argv (F-d25ecc17fd, F-02c4148877).
- **Motivo:** el vigilante es una ayuda, no un límite de seguridad: el agente ya corre con los permisos del usuario.
  Cerrarlo exige rediseñar el formato del spool y el escaneo de procesos.
- **Retomar cuando:** antes del release `v0.1.26`, o al tocar el formato del spool.
- **Riesgo si se olvida:** un agente puede ocultar o disfrazar un comando ante las reglas, el log y el clasificador.
- **Decide:** usuario.

## D-2. ¿Qué límites de recursos poner a listados, vistas y escaneos?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** límites actuales. Sin tope antes de ordenar en `files.rs` `list_directory` (F-1a9a8a74e0); `.git/HEAD`
  sin comprobar que sea un archivo regular en `git.rs` (FIFO, F-652258ffc7); sin tope de PID files en
  `run_processes.rs` (F-d80d182db2); markdown inline cuadrático en `markdown.ts` (F-d5fac678d9); sin virtualizar
  `FileViewer.vue` ni `DiffView.vue` (F-886265c770, F-247dfead5e); sin tope de padres en `git-log.ts` (F-f1c798fdcd);
  24 × 1 MiB de workspaces contra 4 MiB de `config.json` en `workspace_store.rs` (X-64e050dc1b); JSONL de Codex leído
  entero en `agent_usage.rs` (F-e25d9e3cc7).
- **Motivo:** todos congelan o degradan la app con contenido manipulado, sin ejecutar código ni filtrar datos; conviene
  corregirlos juntos con un criterio común de límites.
- **Retomar cuando:** antes del release `v0.1.26`.
- **Riesgo si se olvida:** una carpeta, un commit o una salida de terminal manipulados congelan la ventana.
- **Decide:** agente, con revisión del usuario.

## D-3. ¿Cuánto confiar en las secuencias OSC de la salida de la terminal?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** la salida puede plantar una sesión de agente que se escribe al restaurar el workspace
  (`TerminalPane.vue`, `workspace/agent.ts`; F-cd3a761b65, F-d2dc16916f); el destino de OSC 8 no se muestra antes del
  Ctrl+clic (`terminal-links.ts`, F-453ebabead); OSC 9/99 se reenvía al relay sin límite de tasa (`App.vue`,
  F-08391b8e5b); `shell/osc7.zsh` envía caracteres de control de `$PWD` (F-bbac08b4e9).
- **Motivo:** cada cambio afecta la experiencia de restauración y de enlaces; requiere decidir qué confirmar y qué
  descartar.
- **Retomar cuando:** antes del release `v0.1.26`.
- **Riesgo si se olvida:** un `cat` de un archivo hostil deja comandos que Zu Term escribe en una shell nueva al
  restaurar.
- **Decide:** usuario.

## D-4. ¿Cómo endurecer el ciclo de vida de los celulares del control remoto?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** sin cambios en `remote.rs`. Celulares no aprobados pueden rotar la lista de 8 pendientes
  (`note_pending`, X-4fa754951c); si falla la escritura de `remote.json` al revocar no se envía `RevokeClient`
  (X-7f45b604c1); cambiar la URL del relay con el token vacío envía el token guardado al nuevo host (X-d9a1e1e39f).
- **Motivo:** dos dependen de condiciones poco probables (fallo de disco, cambio de host sin token) y la rotación
  necesita también un límite en el relay privado.
- **Retomar cuando:** antes del release `v0.1.26`, o al cambiar el protocolo del relay.
- **Riesgo si se olvida:** un relay o celular hostil retrasa un emparejamiento legítimo, o un token llega a otro host.
- **Decide:** usuario.

## D-5. ¿Exigir un código de un solo uso al vincular Telegram?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** `telegram/api.rs` `start_chat` vincula el chat privado más reciente que envió `/start`
  (F-2eec26e35b).
- **Motivo:** cambia el flujo de vinculación y su texto de ayuda.
- **Retomar cuando:** antes del release `v0.1.26`.
- **Riesgo si se olvida:** quien conozca el bot y envíe `/start` en el momento justo recibe los avisos de turno.
- **Decide:** usuario.

## D-6. ¿Conservar los permisos al reescribir los settings de los agentes?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** `agent_usage.rs` `write_json_atomic` crea el archivo nuevo con el umask (normalmente 0644)
  (F-cab15f4cc9).
- **Motivo:** solo importa si el archivo original era más estricto; se corrige junto a D-2 en `agent_usage.rs`.
- **Retomar cuando:** antes del release `v0.1.26`.
- **Riesgo si se olvida:** otras cuentas locales leen settings de agentes que eran privados.
- **Decide:** agente.

## D-7. ¿Qué hacer con el aviso de glib 0.18.5 en Linux?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** se mantiene `glib 0.18.5`, dependencia indirecta de tauri en Linux (`Cargo.toml`), con
  GHSA-wrw7-89jp-8q8g / RUSTSEC-2024-0429 (`Variant::array_iter_str`); el código propio no la llama.
- **Motivo:** decidir si es alcanzable exige leer gtk, webkit2gtk, tao, muda y wry; la versión la fija tauri.
- **Retomar cuando:** tauri publique un release con gtk-rs ≥ 0.20, o antes de distribuir binarios para Linux.
- **Riesgo si se olvida:** comportamiento indefinido en Linux si una de esas crates itera un GVariant hostil.
- **Decide:** agente.

## D-8. ¿Son correctas las suposiciones del threat model?

- **Estado:** abierta, 2026-12-26.
- **Provisional:** `docs/THREAT-MODEL.md` marca W1-W6 y V2 como `(assumed)` y deja `Not wanted` casi vacío; la auditoría
  partió de ese borrador. Quedan además 13 hechos para el dueño en el informe (p. ej. límites de mensajes de
  `tungstenite`, rate limit del relay).
- **Motivo:** requiere revisión del dueño.
- **Retomar cuando:** antes de la próxima auditoría o del release `v0.1.26`.
- **Riesgo si se olvida:** la siguiente auditoría prioriza mal o descarta hallazgos reales.
- **Decide:** usuario.
