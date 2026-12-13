# Features in 0.2

Each entry is a user-visible capability or an independently adjustable setting. Defect fixes, performance measurements, and build checks are listed separately. Settings and batch features are available in the Workbench on all three platforms. On Mac, use **Sources → Open Workbench** or the menu-bar command.

## Scan and inputs

1. Windows x64 desktop app.
2. Linux x64 desktop app.
3. Select multiple files in one scan.
4. Scan a folder as a batch.
5. Include subfolders in a batch.
6. Cancel the remainder of a running batch.
7. Follow batch progress.
8. Rescan the previous manual input.
9. Set the maximum batch size.
10. Toggle confirmation for large batches.
11. Read PDF text layers.
12. Read Word DOCX files.
13. Read EPUB chapters in book order.
14. Extract prose from local HTML files.
15. Import SRT subtitles.
16. Import WebVTT captions.
17. Import local log files.
18. Read AVIF images.
19. Read GIF images.
20. Opt in to scanning the first frame of animated images.
21. Count draft words and characters.
22. Copy a result with evidence.

## Detection controls

23. Quick scan profile.
24. Detailed scan profile.
25. Provenance-only image scans.
26. Explicit mixed-signal text result.
27. Show individual passage scores.
28. Set the text AI threshold.
29. Set the image AI threshold.
30. Set the low-signal threshold.
31. Set the disagreement threshold.
32. Set the minimum text length to attempt a scan.
33. Set the minimum text length for a definitive classifier label.
34. Set the maximum number of passages.
35. Toggle the English prose check.
36. Omit URLs from analyzed text.
37. Collapse repeated text lines.
38. Choose adaptive, single, or double image views.
39. Inspect scores from individual image views.
40. Set the minimum thumbnail dimension for a classifier label.
41. Toggle metadata and Content Credentials checks.
42. Set CPU inference threads.
43. Set the idle time before unloading the worker.
44. Set the result cache size or disable it.
45. Verify local model checksums.

## Sources and activity

46. Pause and resume background sources.
47. Watch multiple folders in the Workbench.
48. Set the source check interval.
49. Enable or disable watched text files.
50. Enable or disable watched images.
51. Include existing files when starting a folder watch.
52. Apply ignore patterns to filenames.
53. Opt in to saving local verdict history.
54. Choose whether to retain filenames.
55. Set the history retention limit.
56. Filter activity by verdict.
57. Filter activity by source.
58. Search activity.
59. Sort activity by time or score.
60. Inspect an activity row's evidence.
61. Export filtered activity as CSV.
62. Export filtered activity as JSON.
63. Choose whether exports include timestamps.

## UI, browser and CLI

64. Choose graphite, daylight, or high contrast.
65. Choose compact or comfortable spacing.
66. Set interface text size.
67. Keep the Workbench on top.
68. Start the Workbench minimized.
69. Scan the largest visible browser image on demand.
70. Pause automatic browser scans across sites.
71. Toggle automatic web text scans.
72. Toggle automatic web image scans.
73. Show only likely AI flags on webpages.
74. Set the browser image budget per page.
75. Select the browser scan profile.
76. Toggle reuse of recent browser results.
77. Install native connectors for Chrome, Chromium, Edge, and Brave from the Workbench.
78. Stream per-item CLI results as NDJSON.
79. Summarize batch verdict counts from the CLI.
80. Set a classifier-flag exit code for CLI workflows.
81. Choose a Cautious profile with higher thresholds and a longer minimum passage.

## Defect fixes

- Native Messaging uses a portable framed pipe reader on Windows and POSIX.
- Browser image scans retry after transient fetch or worker failures.
- Page badges clear when automatic scans pause, and settings changes refresh the page's scan policy.
- Desktop folder and file guards reject nonregular inputs and symbolic links before parsing.
- Reports neutralize spreadsheet formulas in user-controlled names.
- Activity reveals saved names only after opt-in. Disabling it removes names from retained activity.
- Oversize text, encrypted PDFs, and unavailable image bytes get actionable results.
- Provenance-only mode checks small image metadata before pixel-quality checks.
- Watched-directory discovery runs off the Workbench UI thread.
- Activity selection survives refreshes and background scans preserve the previous manual rescan target.

## Performance work

Repeated scans can reuse bounded, content-hashed verdicts. Batch ordering keeps similar modalities together, avoiding rebuilds of the model session. Lower-cost thumbnail analysis and one-view mode reduce image work. Quick mode samples fewer text passages and unloads earlier. Menu-bar idle still uses a native Swift process, with models in a separate worker. See [measured results](benchmark-0.2.md).
