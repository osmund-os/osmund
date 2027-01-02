# Weather: where it comes from

**No source is switched on.** The Weather app shows made-up weather and says so at the top, until one is chosen. The reader for MET Norway is written and tested against a pretend server; it waits for a line of text that only the maker of the phone can give.

## What a source would be told

The place, rounded to two decimals (about a kilometre), and what the source demands to know about the app. No name, no account, no number of the phone. Like any website it sees the phone's internet address. Places are looked up in a list on the phone (`crates/osmund-everyday/data`), so nobody is told what is typed. It is asked only while the page shows on a lit, unlocked screen, and not before its last answer has run out.

## The terms, read on 1 January 2027

| Source | In a product that is sold | Free to start | Account | The catch |
| --- | --- | --- | --- | --- |
| **MET Norway** (api.met.no) | Yes: CC BY 4.0 and NLOD 2.0 | Yes, up to 20 requests a second for all phones together | No | Every request must name the app and a way to reach its maker |
| **Open-Meteo** | Not on the free service | Only for non-commercial use | For the paid service | "You may only use the free API services for non-commercial purposes." |
| **Met Office DataHub** | Yes, under its licence | 360 calls a day, then from £9 a month | Yes, with a key | 360 calls are for everyone together, and a key inside a phone can be taken out |

**MET Norway.** What its pages say, as we read them:

- Its questions page: the data is free for commercial use, and "You can use our data (and within reason, our services) for any purpose you like".
- Credit: "Data from MET Norway" or "Based on data from MET Norway."
- Its terms want an identifying User-Agent with the name of the application or domain, and a company email address or a link to a website with contact details. Without them one may be blocked without warning. Made-up names are banned.
- It recommends a server of one's own in between, as it writes down internet addresses and coordinates.

**Open-Meteo** counts "Commercial products or promotional activities" as commercial use, and keeps coordinates in its log for 90 days.

**Met Office** asks for the words "Powered by Met Office data".

## Why MET Norway is not simply on

We were asked to use a neutral name and give no contact. MET Norway requires the opposite: the product's own name and a way to reach whoever makes it. That is a decision for the owner of OSmund, not for a program.

## The choices

1. **MET Norway, asked by each phone.** Free, works today. Put this in `/etc/osmund/mobile/weather.json`, with the product's own website (a page with a way to get in touch), and no person's name or address:

   ```json
   { "source": "met-norway", "agent": "NAME/1.0 WEBSITE" }
   ```
2. **MET Norway through a server of ours.** MET Norway then never sees a phone, and one answer does for everybody in a town. It costs a small server.
3. **Met Office through a server of ours.** The best known name in the UK. It needs an account, a server and, beyond a few users, a monthly fee.
4. **Open-Meteo's paid service.** Simple, and a monthly fee from the start.

We suggest 1 to begin with and 2 when there are many phones.
