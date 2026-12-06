// Prints the AX focused element of a process (role, title/description, value prefix) and,
// with "web", how many AX nodes are reachable under the first AXWebArea: what VoiceOver walks.
// Usage: swift scripts/axfocus.swift <pid> [web]
import ApplicationServices
import Foundation

let pid = pid_t(CommandLine.arguments[1])!
let app = AXUIElementCreateApplication(pid)

func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}
func describe(_ e: AXUIElement) -> String {
    let role = attr(e, kAXRoleAttribute) as? String ?? "?"
    let title = (attr(e, kAXTitleAttribute) as? String) ?? (attr(e, kAXDescriptionAttribute) as? String) ?? ""
    let id = attr(e, "AXIdentifier") as? String ?? ""
    let value = (attr(e, kAXValueAttribute) as? String).map { String($0.prefix(60)) } ?? ""
    return "\(role) title=\"\(title)\" id=\"\(id)\" value=\"\(value)\""
}

print("trusted:", AXIsProcessTrusted())
if let f = attr(app, kAXFocusedUIElementAttribute) {
    print("focused:", describe(f as! AXUIElement))
    var p: AXUIElement? = (f as! AXUIElement)
    var chain: [String] = []
    while let e = p, chain.count < 12 {
        chain.append(attr(e, kAXRoleAttribute) as? String ?? "?")
        p = attr(e, kAXParentAttribute).map { $0 as! AXUIElement }
    }
    print("ancestors:", chain.joined(separator: " < "))
} else {
    print("focused: none")
}

if CommandLine.arguments.count > 2 {
    func walk(_ e: AXUIElement, _ depth: Int, _ inWeb: Bool, _ out: inout (Int, [String])) {
        let role = attr(e, kAXRoleAttribute) as? String ?? "?"
        let nowWeb = inWeb || role == "AXWebArea"
        if nowWeb {
            out.0 += 1
            if out.1.count < 12, role == "AXHeading" || role == "AXLink" || role == "AXWebArea" { out.1.append(describe(e)) }
        }
        guard depth < 40, let kids = attr(e, kAXChildrenAttribute) as? [AXUIElement] else { return }
        for k in kids { walk(k, depth + 1, nowWeb, &out) }
    }
    var out = (0, [String]())
    if let wins = attr(app, kAXWindowsAttribute) as? [AXUIElement] {
        for w in wins { walk(w, 0, false, &out) }
    }
    print("web nodes:", out.0)
    for l in out.1 { print("  ", l) }
}
