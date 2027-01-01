# Places

`places.txt`: 1 line for each place, largest first: name, where it is, latitude, longitude, and its time zone (empty is
Europe/London). Every town, village and hamlet in the UK, and cities elsewhere with 100,000 people or more. Looking a
place up needs no network, so nobody is told what was typed.

From **GeoNames** (geonames.org), under the **Creative Commons Attribution 4.0** licence. It was cut down and its
coordinates were rounded to 2 decimals, which is about a kilometre. The Weather app names GeoNames. Made on 1 January 2027 with:

```sh
# GB.txt, cities15000.txt, admin2Codes.txt and countryInfo.txt from download.geonames.org/export/dump
{
  awk -F'\t' 'FNR==NR { a[$1]=$2; next } $7=="P" && $8!="PPLH" && $8!="PPLQ" { c=$11; n=(c=="ENG"?"England":c=="SCT"?"Scotland":c=="WLS"?"Wales":c=="NIR"?"Northern Ireland":"United Kingdom"); r=a["GB." $11 "." $12]; printf "%d\t%s\t%s\t%.2f\t%.2f\t\n", $15, $2, (r=="" || r==$2 ? n : r ", " n), $5, $6 }' admin2Codes.txt GB.txt
  awk -F'\t' 'FNR==NR { if ($1 !~ /^#/) c[$1]=$5; next } $9!="GB" && $15>=100000 { printf "%d\t%s\t%s\t%.2f\t%.2f\t%s\n", $15, $2, c[$9], $5, $6, $18 }' countryInfo.txt cities15000.txt
} | LC_ALL=C sort -t "$(printf '\t')" -k1,1nr -k2,2 | cut -f2- | awk '!seen[$0]++'
```
