# docker-tui

Docker tools for the terminal, built on one shared core: what Docker Desktop shows in windows, shown where you already work, and driven from the keyboard the way an editor is. Each tool is a command of its own:

- `dockercontainer`: the containers, grouped by compose project. Start, stop, restart, pause and remove them, read their logs, open a shell inside, inspect them, watch what they consume.

More tools will come on the same core: `dockerimage`, `dockervolume`, `dockernetwork`.

## Install

You need [Rust](https://rustup.rs) 1.88 or newer, and `docker` on your `PATH`. The logs of a whole compose project go through `docker compose`; nothing else does.

Straight from GitHub:

```sh
cargo install --git https://github.com/charleshetier/docker-tui
```

Or from a local clone:

```sh
git clone https://github.com/charleshetier/docker-tui
cd docker-tui
cargo install --path .
```

Both install the `dockercontainer` command into `~/.cargo/bin`. Run the same command again to update.

## Use

```sh
dockercontainer
```

The tool runs the `docker` command as you would: its context, its remote host and its credentials are those of your shell. What `docker ps -a` lists there is what you see here, read again every two seconds.

Press `?` inside the tool for the list of shortcuts, or run it with `--help`.

The screens below are drawn with `--plain`; with a Nerd Font the icons are those of Font Awesome.

```text
 ◆ containers                                                            5 running of 8 containers  ? shortcuts
────────────────────────────────────────────────────────────────────────────────────────────────────────────────
   NAME                      IMAGE                     STATUS                         CPU      MEM
 ▾ ▣ blog  0/2                                                                                      ▶  ↻     ✕
 │  ○ mariadb-1              mariadb:11                Exited (0) 3 days ago                        ▶  ↻  $  ✕
 ╵  ○ wordpress-1            wordpress:6               Exited (0) 3 days ago                        ▶  ↻  $  ✕
 ▾ ▣ shop  3/4                                                                       9.5%   402 MB  ■  ↻     ✕
 │  ● api-1                  registry.example.com/sh…  Up 2 hours                    3.6%   180 MB  ■  ↻  $  ✕
▌│  ● db-1                   postgres:16               Up 2 hours (healthy)          4.4%   190 MB  ■  ↻  $  ✕
 │  ● web-1                  nginx:1.27-alpine         Up 2 hours (healthy)          1.6%    32 MB  ■  ↻  $  ✕
 ╵  ○ worker-1               registry.example.com/sh…  Exited (1) 5 minutes ago                     ▶  ↻  $  ✕
 ◐ portainer                 portainer/portainer-ce:…  Up 3 weeks (Paused)                          ■  ↻  $  ✕
 ● redis-cache               redis:7                   Up 5 days                     3.9%   168 MB  ■  ↻  $  ✕
```

### The list

The compose projects come first, each under its header, then the containers that belong to none. A header says how many of its containers run (`3/4`) and adds up what they use. Its containers sit a little to the right, and a thin line runs down from its chevron along them, ending at the last. Under its header a container drops the name of its project: `shop-web-1` reads `web-1`.

| | |
|---|---|
| `j` `k` `↑` `↓` | move |
| `g` `G` | top, bottom |
| `PgUp` `PgDn` `Space` | a page; `Ctrl+U` `Ctrl+D` half a page |
| `Tab` `Shift+Tab` | go to the header of the next, previous compose project |
| `Enter` | open the detail of the line, on its logs |
| `c` | collapse the compose project under the cursor behind its header, or expand it |
| `C` | expand all |
| `v` | the view, and the next key says what: `g` groups by compose project or not, `a` shows or hides the stopped containers, `t` puts the time on each line of the logs |
| `/` | search the names and the images; `Enter` keeps the search, then `n` `N` go to the next and previous match, `Esc` clears it |
| `R` | read again from docker |
| `q` | quit |

### Acting on containers

Every line ends with its buttons, for the mouse, and every button has its key. Red stops and removes, green starts, blue restarts. The buttons of a project always wear their colour; those of a container stay grey and take theirs on the line of the cursor.

| | |
|---|---|
| `s` | start the container, or stop it when it runs |
| `r` | restart |
| `p` | pause, or resume |
| `d` | remove, and the next key says how: `dd` the container, `df` even running, `dv` with its anonymous volumes |
| `o` | open the first published port in the browser |
| `y` | copy, and the next key says what: `yy` the name, `yi` the id, `yh` the short id, `ym` the image, `yp` the ports, `yc` the compose project, `yf` its folder |

Removing asks first: `y` confirms, any other key gives up.

On the header of a project, the action is for all its containers: `s` stops those that run, or starts them all when none does. `dd` there removes the project as `docker compose down` would — its containers stopped then removed, its networks with them — and `dv` its volumes too.

No compose file is read for that: the containers, networks and volumes of a project are found by the label compose put on them. A project is removed just the same when its `docker-compose.yml` is gone, moved, or half written and invalid.

`V` selects lines, as it does in an editor: `j` and `k` extend the selection, the action then applies to every container in it, and `Esc` drops it.

While docker works, the container wears a spinner and says what is happening to it — `Stopping…` — and the outcome is said in the corner, an error in red with docker's own words, wrapped rather than cut when they are long.

### The detail

`Enter` on a container opens its detail beside the list. It has four tabs, and the initial of each is its key:

```text
 ◆ containers        5/8 running │ ● shop-web-1  nginx:1.27-alpine · Up 2 hours (healthy) · 8080:8  ■  ↻  ‖  ✕
─────────────────────────────────┼──────────────────────────────────────────────────────────────────────────────
   NAME                          │  Logs   Terminal   Inspect   Stats                     following · 121 lines
 ▾ ▣ blog  0/2                   │INFO  GET /products/111 200 7ms
 │  ○ mariadb-1                  │INFO  GET /products/112 200 1ms
 ╵  ○ wordpress-1                │INFO  GET /products/113 200 2ms
 ▾ ▣ shop  3/4                   │INFO  GET /products/114 200 3ms
 │  ● api-1                      │WARN  slow query (345ms)
 │  ● db-1                       │INFO  GET /products/116 200 5ms
▌│  ● web-1                      │INFO  GET /products/117 200 6ms
 ╵  ○ worker-1                   │INFO  GET /products/118 200 7ms
 ◐ portainer                     │INFO  GET /products/119 200 1ms
 ● redis-cache                   │ERROR shop-web-1 request 120 failed: upstream timed out while reading response
                                 │INFO  heartbeat 1 at 21:11:44
```

- `L`, the **logs**, which is where the detail opens. They follow their end as `docker logs -f` does, colours included. Scroll up and they stay where you read; `G` follows them again. `/` searches them, `z` wraps the long lines instead of cutting them, `h` `l` scroll sideways. `V` selects lines and `y` copies them; the mouse selects too, and copies by itself (see below for both).
- `T`, a **terminal**: a shell inside the container, `bash` if it has one and `sh` otherwise.
- `I`, what `docker inspect` says of it.
- `S`, the **stats**: what it consumes, as curves (see below).

`V` takes the first line shown, as it does in an editor with the cursor there. `j` and `k` extend the selection, `g` and `G` take it to the first line and to the last, the page keys a page further. `o` goes to its other end, and the same keys then move that end: `V` `j` `o` `j` starts at the second line shown instead of the first, which is the way to choose where it starts when the logs are at their end and no line can be scrolled to the top. All the logs are `g` `V` `G`. `y` copies the selection, `Esc` or `V` drops it.

With the detail open, `Tab` and `Shift+Tab` go to the next and previous container instead, without leaving the detail, on the same tab. The keys of the containers — `s`, `r`, `p`, `d`, `y` — work there as in the list, and the buttons are in the header. `Esc` or `q` closes the detail.

The detail of a compose project — `Enter` on its header — is the logs of all its containers together, each line behind the name of its container, in a colour of its own. It has their stats too, on `S`.

### The stats

`S` shows what the container consumes, one panel for each measure, all above the same axis of time:

```text
 ◆ containers        5/8 running │ ● shop-web-1  nginx:1.27-alpine · Up 2 hours (healthy) · 8080:8  ■  ↻  ‖  ✕
─────────────────────────────────┼──────────────────────────────────────────────────────────────────────────────
   NAME                          │  Logs   Terminal   Inspect   Stats                     last 5 min · - + zoom
 ▾ ▣ blog  0/2                   │ CPU  1.9%                                               max 14.0% · avg 3.2%
 │  ○ mariadb-1                  │      15%                                  ⢠⣦⡀                    ⣤
 ╵  ○ wordpress-1                │                                          ⢠⣿⣿⣷⡀                  ⣼⣿
 ▾ ▣ shop  3/4                   │                                         ⢰⣿⣿⣿⣿⣿⣾               ⢰⣾⣿⣿⡄
 │  ● api-1                      │                                         ⢸⣿⣿⣿⣿⣿⣿⡀              ⢸⣿⣿⣿⡇
 │  ● db-1                       │        0      ⣶⣶⣶⣾⣿⣶⣶⣶⣶⣶⣶⣶⣿⣷⣶⣶⣶⣶⣶⣶⣾⣷⣶⣶⣶⣶⣾⣿⣿⣿⣿⣿⣿⣷⣶⣶⣶⣿⣷⣶⣶⣶⣶⣶⣶⣾⣿⣶⣾⣿⣿⣿⣷⣾⣿⣷⣶⣶⣶⣶⣶⣶
▌│  ● web-1                      │ MEMORY  31 MB  of 512 MB · 6.1%                        max 37 MB · avg 31 MB
 ╵  ○ worker-1                   │    40 MB                                ⢠⣤⣤⣤⣤⣤⣤               ⢠⣤⣤⣤⡀
 ◐ portainer                     │               ⣤⣴⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣦⣤⣤⣤⣤⣤⣤⣤⣤⣴⣶⣶⣶⣾⣿⣿⣿⣿⣿⣿⣷⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣶⣾⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿
 ● redis-cache                   │               ⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿
                                 │               ⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿
                                 │        0      ⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿
                                 │ NETWORK  ↓ 5 kB/s  ↑ 24 kB/s                        max ↓ 95 kB/s ↑ 614 kB/s
                                 │ 800 kB/s                                  ⣀⣀⣀                 ⢀⣀⡀
                                 │                                         ⢸⠉   ⠉⠉⡆              ⢸ ⠈⠉⡆
                                 │                                         ⢸      ⡇              ⢸   ⢇
                                 │        0      ⢠⣤⣀⣀⣀⣀⣀⣀⣤⣤⣤⣤⣀⣀⣀⣀⣀⣠⣤⣤⣤⣄⣀⣀⣀⣀⡸⠒⠒⠒⠒⠒⠒⢼⣀⣀⣀⣤⣤⣤⣤⣀⣀⣀⣀⣀⣀⣤⡼⠒⠒⠒⢼⣀⣀⣀⣠⣤⣤⣤⣄⣀
                                 │ DISK  read 0 B/s  write 0 B/s                   max read 0 B/s write 39 kB/s
                                 │  40 kB/s              ⢸⡆       ⢸⡆       ⢸⡆       ⢸⡆       ⣷        ⣷
                                 │                       ⢸⡇       ⢸⡇       ⢸⡇       ⢸⡇       ⣿        ⣿
                                 │                       ⢸⢣       ⢸⡇       ⢸⡇       ⢸⡇       ⡿⡀       ⣿
                                 │        0      ⢀⣀⣀⣀⣀⣀⣀⣀⣸⣸⣀⣀⣀⣀⣀⣀⣀⣸⣣⣀⣀⣀⣀⣀⣀⣀⣸⣇⣀⣀⣀⣀⣀⣀⣀⣇⣇⣀⣀⣀⣀⣀⣀⣀⣇⣇⣀⣀⣀⣀⣀⣀⣀⣿⣀⣀⣀⣀⣀⣀⣀⣀
                                 │          5 min ago                                                       now
                                 │ PIDS  5                                                        max 7 · avg 5
```

Each panel says what the measure is now, then its highest and its average over the time shown. The memory adds what the container may take at most. The network and the disk have two curves, what comes in and what goes out, each in the colour of its figure in the title. Each scale goes from zero to the first round value above the highest measure.

`-` shows more of the past and `+` less: the last minute, 5 minutes, 15 minutes, or the hour. The wheel does the same over the curves. Nothing older than an hour is kept.

The measures are those of `docker stats`, read for every container from the moment the tool starts: a container opened later already has its curves, and one that has stopped keeps them, with a gap where it was not running. A reading takes docker a second or two, so there is a point every two seconds or so. The CPU of a point is the one of the last second before it. The network and disk rates come from the totals docker counts since the container started, which it writes with three digits: on a container that has moved gigabytes, a rate is only known to a few megabytes.

On a compose project, each panel has one curve for each container, in a colour of its own, and its title says the total of the project. Below, each container is named in its colour, with what it uses now.

A docker that does not know all the measures — podman names some of them otherwise — is read of the CPU and the memory only.

### The terminal

In the terminal the keys are no longer shortcuts: all of them go to the shell, `Esc`, `q` and `Ctrl+C` included, so `vi` and `top` work there as anywhere. The bottom line says where the keys go.

The way out is the one of nvim: `Ctrl+\` then `Ctrl+N` gives the keys back to the tool. From there `j` `k` `PgUp` `PgDn` and the wheel scroll back through what the shell wrote, `Tab` goes to the next container, and `i`, `a` or `Enter` hands the keys to the shell again. A click in the terminal does the same; a click elsewhere takes them back.

A shell stays open until you close it or quit the tool: leave a container, come back, and it is where you left it.

### The mouse

A click selects, `Enter` opens. Clicking a container, or the header of a project, moves the cursor there and opens nothing: the detail is one `Enter` away, as it is from the keyboard. Only a detail that is already open follows the click, on the tab it shows.

A click on a chevron collapses or expands its project, a click on a tab goes to it, a click on a button does what its key does. The wheel scrolls what is under it; over the curves of the stats, it changes the time they show.

Drag the mouse over the logs to select text, from one character to another, across as many lines as you need: it is copied to the clipboard when the button is released, with no key to press. Drag past the top or the bottom and the logs scroll under the pointer. They stop following their end while the button is down, so nothing moves under it, and follow it again once it is released. What was copied stays highlighted until `Esc` or the next click; `y` copies it once more. The text of `docker inspect` is selected the same way.

## Options

| | |
|---|---|
| `--plain` | standard glyphs, without a [Nerd Font](https://www.nerdfonts.com); also `DOCKERTUI_PLAIN=1` |
| `--docker CMD` | the command to run instead of `docker` — `podman`, a wrapper, a full path; also `DOCKERTUI_DOCKER` |
| `--dump` | print the list as text, without the interface |

## Layout of the code

- `src/kit`: what every tool shares. The terminal and its event loop, the `docker` command, the drawing bricks, the text that scrolls (logs, inspect), the terminal inside the terminal, what the containers consume and the curves that show it, search, messages and the clipboard.
- `src/container`: `dockercontainer` — what docker says of its containers (`model`), the state and each action (`app`), keys and mouse (`keys`), drawing (`ui`), with the stats tab on its own (`stats`).
- `src/bin`: one file of a few lines per command.

A new tool is a module beside `container`, a variant in `kit::Tool`, and a binary in `src/bin`.

```sh
cargo test     # no docker needed: the tests feed the tool with lists and note the commands it would run
```
