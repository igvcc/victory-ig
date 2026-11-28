# victory-ig

Fork [VIctory-NVIDIA-RT](https://github.com/Kemerd/VIctory-NVIDIA-RT), który sam jest forkiem
[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA): warstwa, która uruchamia kod konsolowego
tytułu (Xbox Series) na PC i podmienia jego grafikę (D3D12.X → D3D12) oraz interfejsy systemowe.

Ten fork jest strojony i mierzony na jednym komputerze: **Ryzen 9 5900X (12 rdzeni, 2 CCD), GeForce RTX 3070
8 GB, Windows 11**. Wszystkie liczby poniżej pochodzą z logów uruchomień na tym sprzęcie
(`%LOCALAPPDATA%\victory\logs`), z linii statystyk, które warstwa wypisuje co ok. 5 s. Liczby z innych
komputerów są w [docs/findings.md](docs/findings.md).

Repozytorium nie zawiera niczego z gry. Potrzebujesz własnej kopii tytułu. Zasady: [docs/asset-policy.md](docs/asset-policy.md).

## Szybki start

1. Zbuduj: `cargo build --release -p victory` (szczegóły niżej).
2. Połóż `victory.exe` i `PLAY.cmd` obok własnego `game_scarlett_master.exe`.
3. Uruchom `PLAY.cmd`; `PLAY.cmd last` powtarza ostatni wybór bez pytań.

`PLAY.cmd` robi trzy rzeczy, których samo `victory.exe play` nie robi. Przy ręcznym starcie podaj je sam, bo inaczej
dostaniesz czarny ekran (zmierzone niżej):

- zawsze `--set VICTORY_PIPELINE_SAMPLER_TABLE=1`,
- jawne `--rt <preset>` (domyślne `--rt` nie jest `off`),
- usuwa z pliku menu F1 wpisy, które należą do launchera (`RT_PRESET`, `FULLSCREEN`, `MENU_DLSS` …).

Odpowiednik `PLAY.cmd` dla profilu Series S, 1080p→1440p, DLSS Quality, bez RT:

```powershell
victory.exe play game_scarlett_master.exe --series-s --res 1080to1440 --dlss quality --fps 1000 --rt off --upscaler auto --no-framegen-ready --set VICTORY_HDR=0 --set VICTORY_REFLEX=on --set VICTORY_FULLSCREEN=0 --set VICTORY_PIPELINE_SAMPLER_TABLE=1 --fast
```

## Co jest w tym forku

Funkcje z VIctory-NVIDIA-RT i z niezacommitowanej pracy nad nim, zebrane tutaj:

- **Presety ray tracingu** `VICTORY_RT_PRESET` = `off`, `ultra_low`, `low`, `medium`, `high`, `ultra` (`--rt`, menu F1
  na żywo). Preset włącza natywne RT i budowanie BVH (`VICTORY_RT_NATIVE`, `VICTORY_BVH_BUILDER`) i dostosowuje
  limit VRAM dla kart 8 GB.
- **Upscaler** `VICTORY_UPSCALER` = `auto`, `dlss`, `lanczos`, `off`: wywołania FidelityFX tytułu idą do DLSS
  (Streamline) albo do własnego compute upscalera Lanczos-2; `off` zostawia FSR tytułu. Wyostrzanie CAS
  (`VICTORY_SHARPEN`) i Clarity (`VICTORY_CLARITY`) zmieniane na żywo w F1.
- **Menu F1** w grze: RT, upscaler, wyostrzanie, przełączniki wydajności, pełny ekran bez zawieszania okna.
- **Pady PlayStation:** DualSense i DualShock 4 (`gameinput/dualsense.rs`, `dualshock.rs`, `sony.rs`).
- **Podział wątków na dwa CCD** Ryzena (`VICTORY_CCD_SPLIT`): wątki tłumaczenia list na jednym CCD, wątek wysyłający
  i jego pomocnicy na drugim.
- Zestaw przełączników CPU włączanych przez `--fast` (`VICTORY_FAST_REFRESH`, `VICTORY_WATCH_COALESCE`,
  `VICTORY_CARD_STEPS_FAST`, `VICTORY_INCREMENTAL_SWEEP`, `VICTORY_CACHE_RAW_VIEWS`, …); każdy opisany w kodzie tam,
  gdzie jest czytany.

## Co nowego w victory-ig

### Aktualizacja z VIctory-NVIDIA (28.11.2026)

Baza forka to upstream `9341f43` (27.11). Od tamtej pory upstream ma 345 commitów (+40 tys. linii w 149 plikach).
Pliki dobierane ręcznie, jeden po drugim:

| Wzięte z upstreamu | Zostało z forka | Nie wzięte |
|---|---|---|
| HLE: DSP audio (splot mono: telefony, TV, pogłos), zapisy gry, `xmem`, `kernel`, `xasync`, `xstore`, `xg` | rdzeń `victory-gpu` (`host`, `draw`, `shadow`, `descriptor`, `resource`, `menu`, `cores`, `pool`, `streamline` …): ok. 270 kolizji w tych samych liniach | pady PS z upstreamu (`playstation.rs`): fork ma własne |
| loader (`prepare`, `write_sites`), formaty tekstur 189–191, konfiguracja, `victory-game` | `victory-shader` w całości: wersja upstreamu w połączeniu z forkiem psuła tłumaczenie ok. 1100 shaderów (czarny ekran) | mysz i klawiatura upstreamu (`mnk.rs`, `bindings.ini`): fork ma własne przypisania |
| `sampler.rs`: samplery anizotropowe z point mipami jak samplery statyczne | `main.rs` / `build.rs`: własny mechanizm `agility` dla D3D12 | AMD FSR 3 frame gen, MFG Unlocker, `get-d3d12.ps1`: wymagają ich launchera |
| dokumentacja (RTX 5070 Ti, 5080, 5090 D, Linux/Proton, pamięć Windows) | `copystat`, `bink`, `runtime`, `warm`: wołają rdzeń upstreamu | workflowy moderacji z `.github` |

Stan po aktualizacji: workspace kompiluje się we wszystkich wariantach (zwykły, testy, `diagnostics`),
`cargo xtask policy` przechodzi (308 plików), 996 testów przechodzi poza zestawem shaderowym, który wymaga karty.
Kilka testów `watch` i `shadow` bywa niestabilnych w równoległym przebiegu (wspólny stan globalny), pojedynczo
przechodzą; tak było już przed aktualizacją.

### Nowe przełączniki (domyślnie wyłączone, bez nich zachowanie jak wcześniej)

| Przełącznik | Co robi | Zmierzone na 5900X + 3070 |
|---|---|---|
| `VICTORY_SHARDED_STAMPS=1` | Znaczniki „nic nowego” w kopiach pamięci tytułu liczone osobno dla każdego bloku 64 KiB, zamiast jednej epoki dla całej pamięci | Trafienia bez blokady: 0 → 264 na klatkę; fps 17,7 → 18,0 (w granicach szumu) |
| `VICTORY_ALLOCATOR=mimalloc` | Alokator procesu: mimalloc zamiast sterty Windows (wybór przed `main`, ze środowiska) | Wątek wysyłający 66,0 → 63,8 ms; fps bez zmian (14,7 / 13,0, inna scena) |

Nowe linie statystyk przy `VICTORY_REFRESH_SPLIT=1` (włącza je `--fast`):

- `'nothing new' checks by the way they were answered`: jak rozstrzygane są sprawdzenia kopii bez zmian.
- `refreshes of watched memory`: gdzie idzie czas odświeżeń (pytanie o zapisy, przejście po stronach, kopia).

## Pomiary na Ryzen 9 5900X + RTX 3070 8 GB

Profil Series S, 1080p → 1440p, DLSS Quality, okno, bez RT, `--fast`. Średnie z 12 linii po ok. 5 s, gra
bez ruchu po wczytaniu zapisu.

| Scena | fps (średnia / mediana) | Klatka | Wątek wysyłający | Karta zajęta |
|---|---|---|---|---|
| Wnętrze domu | 17,7 / 17,8 | 56 ms | 52 ms | ok. 74 % |
| Na zewnątrz, noc | 14,7 / 15,3 | 69 ms | 66 ms | ok. 70 % |
| Ekrany startowe | 60 (limit odświeżania) | 16,7 ms | – | – |

**Klatkę trzyma wątek wysyłający, nie karta.** Karta czeka za nim 16–26 ms na klatkę. Obniżanie rozdzielczości nie
pomaga. Rozkład czasu tego wątku we wnętrzu (ok. 53 ms):

| Część | ms na klatkę |
|---|---|
| Kroki list, w tym rundy odświeżeń kopii | 30 (odświeżenia: 18–21) |
| Pytania jądra o zapisy (write watch) | 7,6–8,3 |
| Kopie w pamięci karty | 6,2–6,7 |
| Planowanie kroków na karcie | 5,4–6,2 |

Odświeżenia w szczegółach (wszystkie wątki razem, na klatkę): ok. 930 odświeżeń pamięci obserwowanej, z tego
ok. 330 zakresów ≥ 1 MiB; **55–70 ms to samo pytanie, co zostało zapisane**, a 28–33 ms przejście po stronach
i kopia (ok. 45–60 MB). Ok. 5 600 sprawdzeń „nic nowego” kosztuje 11–14 ms. To jest następny cel.

Próby, które nie przyspieszyły, z liczbami, żeby nikt nie powtarzał ich w ciemno:

| Próba | Wynik |
|---|---|
| Duże odświeżenia (≥ 1 MiB) po rundzie, rozdzielane na wątki | rundy 25,0 → 6,1 ms, ale +33–41 ms odłożonej pracy; wątek wysyłający 77 → 82 ms. Wycofane |
| mimalloc | −2,2 ms wątku wysyłającego, fps bez zmian |
| Znaczniki per blok | +264 trafienia na klatkę, fps bez zmian; ok. 4 100 sprawdzeń trafia na stronę zakresu zajętą częściowo, której nie wolno oznaczyć |

## Znane problemy (z logów na tym sprzęcie)

- **Czarny ekran bez `VICTORY_PIPELINE_SAMPLER_TABLE=1`.** Ok. 1050 pipeline'ów z wbudowanymi samplerami omija
  bibliotekę pipeline'ów: sterownik tworzy je od zera w każdym uruchomieniu (średnio 1,3 s, najdłużej 17,8 s), a w
  świecie powstaje ok. 20 na minutę. Do tego czasu ok. 1300 rysowań na klatkę odpada. `PLAY.cmd` ustawia go zawsze.
- **Cache przez dowiązanie (junction) na inny dysk.** Gdy `%LOCALAPPDATA%\victory\cache` jest dowiązaniem, Windows
  odrzucał tworzenie nowych plików w trybie `CREATE_NEW` („plik już istnieje”), a każdy nowy shader kończył się
  niepowodzeniem tłumaczenia. Obejście: `VICTORY_CACHE_DIR` wprost na docelowy folder.
- **8 GB VRAM to mało.** Przy RT i długiej grze użycie przekraczało budżet (7934 MB przy 7001 MB): DLSS zgłaszał
  „out of VRAM”, a raz D3D12 skończyło się `E_OUTOFMEMORY` i wyjściem gry.
- **Pula dynamicznych slotów widoków** potrafi się skończyć (tytuł chce ok. 1,25 mln widoków przy limicie 1 mln).
  Wtedy warstwa czeka na kartę przy każdym braku slotu i klatka się wydłuża.
- **Twarze:** przy domyślnym `VICTORY_LEAVE_OUT` jeden z pominiętych przebiegów to przenoszenie siatek twarzy
  (`PLAY_FACES_FIX.cmd` z upstreamu go nie pomija). Na zrzutach postacie miały świecące oczy.
- Rzadka awaria samego tytułu przy wczytywaniu (zapis pod adres zerowy); następne uruchomienie przechodzi.

## Budowanie

Wymagania: Rust (wersja z `rust-toolchain.toml`), MSVC, Windows 10/11.

```powershell
cargo build --release -p victory
cargo xtask policy
cargo test --workspace --no-fail-fast
```

Wariant z cechą `diagnostics` (zrzuty klatek, oś czasu, liczniki alokacji):
`cargo build --profile diag -p victory --features diagnostics`.

Nie buduj do `target\release`, gdy gra działa z tego pliku: system trzyma plik i build kończy się
„Odmowa dostępu”. Użyj osobnego `CARGO_TARGET_DIR`.

Zasady pracy nad kodem: [AGENTS.md](AGENTS.md). Architektura: [docs/architecture.md](docs/architecture.md).
Poprzednie README: [VIctory-NVIDIA-RT](docs/README-nvidia-rt.md), [foxhound](docs/README-foxhound.md),
[fxceless](docs/README-fxceless.md).

## Autorzy i licencja

Zbudowane na pracy [VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA) i jego współtwórców oraz
[VIctory-NVIDIA-RT](https://github.com/Kemerd/VIctory-NVIDIA-RT). Pełna lista podziękowań jest w poprzednim
README ([docs/README-nvidia-rt.md](docs/README-nvidia-rt.md)).

GPL-3.0-or-later, jak projekty, z których powstał. Zobacz [LICENSE](LICENSE). Jedyny plik, którego licencja nie
obejmuje, jest wymieniony w [docs/asset-policy.md](docs/asset-policy.md).
