# Datasheets

`docs/public/datasheets/` holds copies of the datasheets, reference manuals and
application notes for the chips and board components that the weirdware docs
cover. The docs site serves them from `/datasheets/` and lists them on chip
and board pages from the manifest in
[`docs/src/data/datasheets.json`](../../src/data/datasheets.json).

Local files are mirrored unchanged from the manufacturers or, where a
manufacturer does not publish a document, from the distributor or partner
that does. Each document remains the copyright of its manufacturer and is
subject to the terms printed in it. For documents with copying restrictions, link to the source instead.
See [Redistribution terms](#redistribution-terms). For the current revision,
check the source listed for each file.

Where available, entries list both languages. Nothing in this
directory is a machine translation. When only one language exists, the
manifest entry says so in `notes`.

## Layout

```
<vendor>/<part>/<descriptive-name>-<lang>-<revision>.pdf
```

All names are lowercase with hyphens, for example
`wch/ch32x035/ch32x035-datasheet-en-v2.3.pdf`. `<lang>` is `en` or `zh`.

## Add or update a document

For an external source, use `"external": true` and `source_url`. Omit `file`,
`bytes` and `sha256`. Only mirror documents cleared for redistribution.

1. Download the PDF from the manufacturer into a scratch directory. Use a
   distributor mirror such as LCSC only when the manufacturer does not offer
   the file, and record that with `"official": false`.
2. Check that it is a real PDF (`file`, a `%PDF-` header, `pdfinfo`) and read
   the revision and date from the document itself.
3. Copy it into this tree using the naming rule above. When you replace an
   older revision, delete the old file in the same commit.
4. Add or update its entry in `docs/src/data/datasheets.json`:

   ```sh
   shasum -a 256 docs/public/datasheets/<vendor>/<part>/<file>.pdf
   wc -c < docs/public/datasheets/<vendor>/<part>/<file>.pdf
   ```

   Set `sha256`, `bytes`, `revision`, `retrieved` (the download date,
   `YYYY-MM-DD`), `source_url`, `official` and `notes`. A translated edition
   sets `translation_of` to the `id` of the original-language entry.
   `parts` uses the part ids from the docs (`ch32x035`, `d121`, `gt911`), a
   lowercase part number for other components. Use `archived: true` for records
   retained for provenance outside the public guides.

## Sources

Retrieved 2026-11-11 unless noted.

### WCH

| File | Source |
| --- | --- |
| `wch/ch32x035/ch32x035-datasheet-{zh,en}-v2.3.pdf` | [wch.cn](https://www.wch.cn/downloads/CH32X035DS0_PDF.html), [wch-ic.com](https://www.wch-ic.com/downloads/CH32X035DS0_PDF.html) |
| `wch/ch32x035/ch32x035-reference-manual-zh-v2.0.pdf` | [wch.cn](https://www.wch.cn/downloads/CH32X035RM_PDF.html) |
| `wch/ch32x035/ch32x035-reference-manual-en-v1.9.pdf` | [wch-ic.com](https://www.wch-ic.com/downloads/CH32X035RM_PDF.html) |
| `wch/qingke-v4/qingke-v4-processor-manual-{zh,en}-v1.5.pdf` | [wch.cn](https://www.wch.cn/downloads/QingKeV4_Processor_Manual_PDF.html), [wch-ic.com](https://www.wch-ic.com/downloads/QingKeV4_Processor_Manual_PDF.html) |
| `wch/ch340/ch340-datasheet-{zh,en}-v3d.pdf` | [wch.cn](https://www.wch.cn/downloads/CH340DS1_PDF.html), [wch-ic.com](https://www.wch-ic.com/downloads/CH340DS1_PDF.html) |
| `wch/ch32x035/ch32x035-evaluation-board-*.pdf`, `ch32x035-iap-zh-v1.1.pdf`, `boot-area-as-user-flash-zh-v1.2.pdf`, `wch/pioc/*.pdf` | WCH's [openwch/ch32x035](https://github.com/openwch/ch32x035/tree/af1c85f9dada11d71ceaa8866b8874399567e97e) repository, commit `af1c85f` |

### ArtInChip

| File | Source |
| --- | --- |
| `artinchip/d12x/d12x-datasheet-zh-v1.0.pdf` | LCSC mirror for [D121BAV (C22379933)](https://www.lcsc.com/product-detail/microcontrollers-mcu-mpu-soc_artinchip-d121bav_C22379933.html) |
| `artinchip/d12x/d12x-datasheet-en-v1.5.pdf` | ArtInChip's datasheet as shipped in Guition's public `JC8048Q350.zip` on [pan.jczn1688.com](https://pan.jczn1688.com/), retrieved 2026-10-27 |

ArtInChip's own download site (`aicdoc.artinchip.com/out/downloads/`)
returned HTTP 403 and `www.artinchip.com` timed out when these were collected,
so the D12x user manual and hardware guide are not here yet.

### Goodix

Goodix does not publish GT911 documents publicly. These are copies hosted by
display and module vendors.

| File | Source |
| --- | --- |
| `goodix/gt911/gt911-datasheet-zh-rev11.pdf` | [Espressif](https://dl.espressif.com/dl/schematics/GT911.pdf) |
| `goodix/gt911/gt911-datasheet-en-rev10.pdf` | [Waveshare](https://files.waveshare.com/wiki/common/GT911_Datasheet.pdf) |
| `goodix/gt911/gt911-programming-guide-en-rev10.pdf` | [Electronic Assembly](https://www.lcd-module.de/fileadmin/eng/pdf/zubehoer/GT911_Programming_Guide_Rev.10.pdf) |

### Guition JC4827Q343 components

| File | Source |
| --- | --- |
| `puya/p25q128h/p25q128h-datasheet-en-v1.6.pdf` | [Puya](https://www.puyasemi.com/en/h_series653/3180.html) |
| `guition/jc4827q343/jc4827b043n-panel-specification-en-v01.pdf` | Guition's public file server [pan.jczn1688.com](https://pan.jczn1688.com/), `Bare screen/JC4827B043N.pdf`, retrieved 2026-10-27 |

Guition publishes no JC4827Q343 schematic. The JC4827B043N panel is a
480x272 RGB panel of the same size; it has not been confirmed as the panel
fitted to the Q343.

### ch32-pico components

| File | Source |
| --- | --- |
| `silergy/sy8301/sy8301-datasheet-en-rev0.9a.pdf` | LCSC mirror for [SY8301ABC (C2927130)](https://www.lcsc.com/product-detail/dc-dc-converters_silergy-corp-sy8301abc_C2927130.html) |
| `ti/tvs2200/tvs2200-datasheet-en-slvsed5c.pdf` | [Texas Instruments](https://www.ti.com/lit/ds/symlink/tvs2200.pdf) |
| `st/usblc6-2/usblc6-2-datasheet-en-rev7.pdf` | [STMicroelectronics](https://www.st.com/resource/en/datasheet/usblc6-2.pdf) |
| `cj/b5819w/b5819w-datasheet-en-rev-d.pdf` | LCSC mirror for [B5819W SL (C8598)](https://www.lcsc.com/product-detail/schottky-diodes_jiangsu-changjing-electronics-technology-co-ltd-b5819w-sl_C8598.html) |

The ch32-pico hardware repository does not publish a schematic PDF.

## Redistribution terms

The following documents are external links only. Do not add local copies
without verifying permission to redistribute them.

- Goodix GT911 documents are marked "GOODIX CONFIDENTIAL" and state that
  reproduction or distribution without written consent of Goodix is
  prohibited.
- The ArtInChip D12x datasheets state that no part may be reproduced without
  written permission from ArtInChip.
- The Silergy SY8301 document is marked "Confidential- Prepared for Customer
  Use Only".
- The TI datasheet grants permission to use it only for developing an
  application with the TI part and prohibits other reproduction.
