# Agent notes

## One place for export and share actions

Decision: `/reports/export` (the **Export & share** sub-page) is the single
place for log export, download, copy and share actions. The option buttons
were removed from the main tabs because showing the same actions in many
places made those pages busy and duplicated behavior.

Requirement:

- Today ("Today so far"), Reports, Insights and Settings must not have direct
  copy, share, print, CSV or JSON export buttons for logs.
- Each of those pages shows one link to `/reports/export`:
  - Today: `/reports/export` (today's date is the default).
  - Reports: `/reports/export?date=<selected day>`.
  - Insights: `/reports/export#insights-share`.
  - Settings: `/reports/export`.
- All export and share actions live in `templates/reports_export.html`:
  share this day, share insights (last 7 days), open the pediatrician visit
  summary, and download day summary (.txt), day CSV, day JSON, all logs CSV
  and all logs JSON.
- Each summary has one action button, **Share summary** (or **Share insights
  summary**). Copy summary is not a separate button: the share action opens the
  device share sheet when available and copies to the clipboard when not.
  Do not add a separate copy-summary button.
- Hidden summary source elements (`#report-summary-text`, `#report-link`,
  `#insights-summary-text`) belong on the export sub-page only.
- To add a new export or share action, add it to the export sub-page and link
  to it from the relevant pages. Do not duplicate the action on page headers.
- The full-family backup (`/backup.json`) in Settings is a disaster-recovery
  feature, not a log export, so it stays in Settings.
