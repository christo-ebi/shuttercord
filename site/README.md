# The website

For people who use the Android app. A one-page introduction with a tappable tour of the app, plus the guides. Built with
[Hugo](https://gohugo.io/) and the [Blowfish](https://blowfish.page/) theme.

## Preview it

You need Hugo **extended**, 0.169 or newer. From the repository's root:

```bash
git submodule update --init      # the theme, once
hugo server -s site              # then open the address it prints
```

## Change it

| To change | Edit |
| --- | --- |
| The words on the home page | `data/home.toml`, and the top section in `layouts/partials/home/custom.html` |
| The guides and the privacy page | `docs/*.md` and `PRIVACY.md`. The site reads them directly, and puts everything about the Linux app on one page, marked as a work in progress |
| The changelog and the **Download** button | `CHANGELOG.md`. The button says "Coming soon" until the first heading like `## 1.0.0 (2027-03-01)`, then links to the latest GitHub release |
| The "What's been tested" table | The table in the main `README.md`. The home page shows its Android column, the Linux page the other one |
| Colours, shapes and motion | `assets/css/custom.css` and `assets/css/schemes/shuttercord.css` |
| The tour, clips and animations | `assets/js/site.js` |

## Update the screenshots

The pictures show the app with its simulated camera:

- `assets/screens/light` and `assets/screens/dark`: the same screens in both themes, 720 pixels wide
- `assets/clips`: two short recordings, each with a still picture

`assets/img/linux.webp` shows the Linux app, taken with
[its own screenshot option](../docs/development.md#check-a-layout-quickly).

`data/tour.json` says where the buttons are on each screen, in percent (left, top, width,
height). If a button moves in the app, change it there too.

## Publish it

Nothing is published yet. Once the repository is public and **Settings → Pages → Source** is
set to **GitHub Actions**, run the **Website** workflow from the Actions tab. From then on,
publishing a GitHub release updates the website by itself. For other changes, run the
workflow again.
