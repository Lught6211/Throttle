# Throttle

Makes your NVIDIA GPU faster, cooler or quieter with one click, and puts the old settings back if anything ever goes wrong.

Works on Windows 10 and 11 and on Linux, on desktops and laptops.

## Install

Download it from the **Releases** page of this repository:

1. **Windows:** `Throttle-Setup` installs it. The single `Throttle` exe runs without installing.
2. **Ubuntu, Debian, Mint:** the `.deb` file, with `sudo apt install ./throttle-gpu_*.deb`.
3. **Other Linux:** unpack the `.tar.gz` and start `throttle`.

You need the normal NVIDIA driver. Windows may warn about an unknown publisher, because the files are not signed.

## Use

1. Click a mode: **Gaming**, **AI work**, **Quiet** or **Balanced**. **Off** means no mode, so the GPU runs like without Throttle.
2. Press **Keep** if everything looks fine. If you do nothing, the old settings come back.
3. Run **Scan everything** on the **Boost** page once. It finds the best safe clocks for your own GPU and then the lowest voltage for them, in about 14 minutes.
4. Look at **What holds this PC back** on the same page. It lists the worst thing first, like a single RAM stick, a weak charger or a screen that runs through the wrong chip, and shows you step by step how to fix it.
5. Want proof? Turn on **Count the frames of my games** on the Boost page, then play the same place with **Off** and with **Gaming**. Boost shows the difference, also as a picture that you can paste into a chat.
6. Tell it how a mode feels, like too hot or too slow, and it adjusts itself.
7. Open **Games** and press **Watch my games**. After a minute of playing it tells you why your GPU is not full: the processor, the VRAM, a frame limit, heat or watts. Then start the test while you play. Throttle switches between setups, compares the frames and keeps what is really faster in that game. On a laptop it also tries a slower processor, because both chips share the same heat and watts. You can also set the NVIDIA driver settings of a game there, test Resizable BAR, and add a game by its exe file.
8. Open **Fans** for your own fan curve, a fixed speed or full speed. It works on HP gaming laptops and on cards that let the driver steer the fan.
9. Pick a power level for the charger and one for the battery on the **Boost** page: Saver, Balanced or Highest.
10. After each game Boost tells you in one sentence what held it back and what to do next. This needs the frame counter too. If the same game with the same settings gets slower over time, Boost warns you and says if the driver or heat is the reason.
11. **RAM** on the Boost page shows how full it is and who uses the most, with a button to close each one. On Windows, **Free RAM** takes back what programs in the background do not use right now, and a switch lets Throttle do that by itself while you play.
12. **Other people with your laptop** on the Boost page shows what others got out of the same model. You can share your own result too.

**Settings** has 4 designs (Cockpit, Glass, Studio and Terminal), 10 themes, colors, a different Drive page and sizes from 50 to 200 %.

On Windows the **X only hides the window**, so modes, fans and the watchdog go on. Click the icon next to the clock to open Throttle again. Right click it for quick options and **Exit**. You can change that in Settings.

Want more control? Go to **Settings** and switch to **Advanced**. You get sliders, a graph, a temperature limit, automatic modes for each program and more.

## The Lab

You find it in the **Advanced** view. These tools go further, so everything is off until you turn it on.

* **GPU undervolt:** finds the lowest voltage for your clocks by itself. Less heat, fewer watts, and often more speed on laptops.
* **HP laptops:** all the watts the GPU may get.
* **Processor undervolt:** only Intel, and only if the BIOS allows it. On Windows it needs the free driver [PawnIO](https://github.com/namazso/PawnIO.Setup/releases/latest) and `IntelMSR.bin` from [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules/releases/latest). **Install it for me** on the Lab page does both, and only after you click it.
* **Memory integrity:** tells you what it costs and opens the page of Windows with the switch.

Too little voltage can crash a game or freeze the PC, so save your work first. If the PC goes down while an undervolt is on, Throttle turns it off at the next start. It never goes above the factory voltage and never touches the heat limits.

## Update and uninstall

* **Update:** Throttle tells you when a new version is on GitHub. **Update now** installs it over the old one, and **Open the release page** is there if that does not work. You can also run the new setup by hand. Your modes and results stay. Run the scan again only after a new NVIDIA driver, and the app tells you when.
* **Uninstall:** go to **Settings**. You can keep your settings for later or delete everything.

## Good to know

* A second small process, the watchdog, makes all changes. It undoes them if the app crashes or freezes or the driver restarts.
* There is no list of GPU models. Throttle asks your driver what works, so new cards and drivers need no update. Many laptops do not allow changes to power or fans.
* Overclocking always has a small risk, even when the test passes. If a game crashes, click **It crashed**.
* No tracking, no firmware changes. Throttle only uses the internet to look for a new version on GitHub, which you can turn off in Settings. It also does if you click the button for PawnIO or the one for the results of other people. Almost everything uses documented functions. Three things do not: the GPU undervolt, the fans and watts of HP laptops, and the Resizable BAR switch. They use what open tools and the Linux kernel found out.
* Your fan setting only works while Throttle runs, also as an icon. After that, or after a crash, the laptop or the driver takes over again. From 88 °C on the fans go to 80 % or more, whatever you set.
* **Highest** and **Saver** are two extra power plans in Windows. The uninstaller removes them.
* NVIDIA driver settings of a game stay in the driver, also when you uninstall Throttle. Turn them off on the Games page first if you do not want them.
* Processor turbo only changes if you turn that on for a mode. The watchdog puts it back as well, and it never stays off after you close Throttle.
* The test for the best balance can limit the top speed of your processor in one game. The watchdog puts that back like everything else. **Forget it** on the Games page removes the setup of a game.
* **Free RAM** closes nothing and leaves games, voice chat and recording alone. It helps when your RAM is almost full. With enough free RAM it does not make anything faster, and the other programs can be slow for a moment when you go back to them.
* **Share my result** only opens a page on GitHub with your laptop model, GPU, driver, clocks, game and frames filled in. You send it there yourself, and then everybody can see it with your GitHub name. Results of others are only shown and never used for your GPU.
* The numbers use the font [Saira](https://github.com/Omnibus-Type/Saira), which is free under the SIL Open Font License. The license is in `assets/fonts`.

## License

Throttle is free for private use, for schools and for everything else that makes no money. You may read the code, but you may not sell it, share your own copies of it or use it in other projects without asking. These are the terms of the [PolyForm Strict License](LICENSE.md). The open source parts inside are listed in `THIRD_PARTY.txt`.

## Build it yourself

1. Install [Rust](https://rustup.rs). On Windows also install the [Build Tools](https://visualstudio.microsoft.com/downloads/) with **Desktop development with C++**.
2. Run this in the project folder:

```
cargo dist
```

This builds the app and all setup files and puts them into the `dist` folder. Each run replaces the old ones.

The setup files need a few extra tools. Install them once, then open a new terminal. Without them you still get the Windows exe.

```
winget install NSIS.NSIS
winget install zig.zig
cargo install --locked cargo-zigbuild
```

If the build stops with `memory allocation failed`, your PC ran out of RAM. Close other programs, or set `CARGO_BUILD_JOBS` to 4 first.

To give a new version to everybody, make a release on GitHub with a tag like `v2.3.0` and put the files from `dist` into it. Do not rename them, because Throttle looks for these names.

For working on the code: `cargo test` runs the tests, and `cargo run -- --demo` starts the app with a pretend GPU.
