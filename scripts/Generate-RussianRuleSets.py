"""Extract the existing pinned Xray geodata categories for sing-box inline rule sets."""

import argparse
import hashlib
import ipaddress
import json
from pathlib import Path


def varint(data, at):
    value = 0
    for shift in range(0, 70, 7):
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        if byte < 128:
            return value, at
    raise ValueError("bad varint")


def fields(data):
    at = 0
    while at < len(data):
        tag, at = varint(data, at)
        if tag % 8 == 0:
            value, at = varint(data, at)
        elif tag % 8 == 2:
            size, at = varint(data, at)
            value = data[at : at + size]
            at += size
        else:
            raise ValueError(f"unknown protobuf wire type in field {tag >> 3}")
        yield tag >> 3, value


def category(path, digest, name):
    payload = path.read_bytes()
    if hashlib.sha256(payload).hexdigest() != digest:
        raise ValueError(f"checksum mismatch for {path.name}")
    for _, group in fields(payload):
        if next(fields(group)) == (1, name):
            return [dict(fields(entry)) for number, entry in fields(group) if number == 2]
    raise ValueError(f"missing category {name!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dat_directory", type=Path)
    parser.add_argument("output_directory", type=Path)
    args = parser.parse_args()
    args.output_directory.mkdir(parents=True, exist_ok=True)

    geoip = category(args.dat_directory / "geoip.dat",
                    "9dc8e7de8db8300ce27b606f4a30632265713d2f33bcc568c0d2c44c825c8687", b"RU")
    networks = [ipaddress.ip_network((ipaddress.ip_address(ip[1]), ip.get(2, 0))) for ip in geoip]
    cidrs = [str(network) for version in (4, 6) for network in
             ipaddress.collapse_addresses(net for net in networks if net.version == version)]
    geosite = category(args.dat_directory / "geosite.dat",
                       "3f0a3587c23ad94855c839bf5429ffbd7aba752d14757f2ebc340cb262395624", b"CATEGORY-RU")
    types = ("domain_keyword", "domain_regex", "domain_suffix", "domain")
    domains = {key: sorted({item[2].decode() for item in geosite if item.get(1, 0) == index})
               for index, key in enumerate(types)}
    domains = {key: values for key, values in domains.items() if values}
    for name, rule in (("geoip-ru", {"ip_cidr": cidrs}), ("geosite-category-ru", domains)):
        destination = args.output_directory / f"{name}.json"
        destination.write_text(json.dumps(rule, ensure_ascii=True, separators=(",", ":")) + "\n", encoding="utf-8", newline="\n")
    print(f"{len(cidrs)} address ranges, {sum(map(len, domains.values()))} domain entries")


if __name__ == "__main__":
    main()
