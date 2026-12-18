package dev.bintier.control.network

import java.net.InetAddress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkComponentsTest {
    @Test
    fun configEndpointRequiresExplicitPortAndEncodesUsernameAsPathSegment() {
        assertEquals(
            "tcp://127.0.0.1:11010/alice",
            validUrl("tcp://127.0.0.1:11010", "alice"),
        )
        assertEquals(
            "wss://[2001:db8::1]:443/%E5%BC%A0%E4%B8%89%20%2F%3F%23%40",
            validUrl("wss://[2001:db8::1]:443/", " 张三 /?#@ "),
        )
        for (invalid in listOf(
            "http://127.0.0.1:11010",
            "tcp://127.0.0.1",
            "tcp://user@127.0.0.1:11010",
            "tcp://127.0.0.1:11010/path",
            "tcp://127.0.0.1:11010?x=1",
            "tcp://127.0.0.1:11010#fragment",
            "tcp://127.0.0.1:0",
            "tcp://127.0.0.1:65536",
            "tcp://bad host:11010",
            "tcp://[2001:db8::1]",
        )) {
            assertTrue(invalid, ConfigServerEndpoint.build(invalid, "alice") is ConfigEndpointResult.Invalid)
        }
        assertTrue(ConfigServerEndpoint.build("tcp://127.0.0.1:11010", " ") is ConfigEndpointResult.Invalid)
    }

    @Test
    fun networkInfoParserUsesOnlyReadinessFieldsAndUnsignedIpv4() {
        val parsed = NetworkInfoParser.parse(
            """{
                "map":{
                  "room-a":{
                    "running":true,
                    "my_node_info":{"virtual_ipv4":{"address":{"addr":3232235521},"network_length":24}},
                    "peer_urls":["tcp://203.0.113.10:11010"],
                    "network_secret":"top-secret",
                    "machine_id":"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"
                  },
                  "room-b":{
                    "running":true,
                    "myNodeInfo":{"virtualIpv4":{"address":{"addr":167772161},"networkLength":30}}
                  }
                },
                "error":"raw://sensitive",
                "peers":["tcp://203.0.113.10:11010"]
            }""",
        )
        assertNotNull(parsed)
        val roomA = parsed!!.getValue("room-a")
        assertTrue(roomA.ready)
        assertEquals(3232235521L, roomA.ipv4Address)
        assertEquals(24, roomA.ipv4Prefix)
        assertEquals(30, parsed.getValue("room-b").ipv4Prefix)
        assertFalse(roomA.toString().contains("3232235521"))
        val negative = NetworkInfoParser.parse(
            """{"map":{"x":{"running":true,"my_node_info":{"virtual_ipv4":{"address":{"addr":-1}}}}}}""",
        )!!.getValue("x")
        assertFalse(negative.ready)
        assertNull(negative.ipv4Address)
        val stringAddress = NetworkInfoParser.parse(
            """{"map":{"x":{"running":true,"my_node_info":{"virtual_ipv4":{"address":{"addr":"3232235521"},"network_length":24}}}}}""",
        )!!.getValue("x")
        assertFalse(stringAddress.ready)
        assertNull(stringAddress.ipv4Address)
    }

    @Test
    fun tunBindingParserIgnoresUnknownAndSensitiveFields() {
        val binding = TunBindingJson.parse(
            """{
                "attached":["room-a"],"rejected":[],"addresses":["10.20.0.2/24"],
                "routes":["10.20.0.0/24"],"dns":"100.100.100.101",
                "network_secret":"top-secret","peer_urls":["tcp://203.0.113.10:11010"],
                "machine_id":"018f2f74-4d7e-7c3a-9d2b-6f1c3a0b9e11"
            }""",
        )
        assertNotNull(binding)
        binding!!
        assertTrue(binding.covers(listOf("room-a"), requireAddress = true))
        assertFalse(binding.covers(listOf("room-a", "room-b"), requireAddress = true))
        assertFalse(binding.copy(rejected = listOf("room-a")).covers(listOf("room-a"), requireAddress = true))
        assertFalse(binding.copy(addresses = emptyList()).covers(listOf("room-a"), requireAddress = true))
        assertFalse(binding.toString().contains("10.20.0.2"))
        assertFalse(binding.toString().contains("top-secret"))
        assertFalse(binding.toString().contains("203.0.113.10"))
        assertNull(TunBindingJson.parse("""{"attached":["a"],"rejected":[],"addresses":[],"routes":[],"dns":{}}"""))
        assertNull(TunBindingJson.parse("""{"attached":[1],"rejected":[],"addresses":[],"routes":[]}"""))
    }

    @Test
    fun vpnSpecParsesLiteralCidrsAndRejectsHostNames() {
        val ipv4 = VpnCidr.parse("10.20.0.2/24")
        assertNotNull(ipv4)
        assertEquals(24, ipv4!!.prefix)
        assertFalse(ipv4.toString().contains("10.20.0.2"))
        assertNotNull(VpnCidr.parse("::/0"))
        assertNotNull(VpnCidr.parse("2001:db8::1/128"))
        assertNull(VpnCidr.parse("example.com/24"))
        assertNull(VpnCidr.parse("10.0.0.1/33"))
        assertNull(VpnCidr.parse("10.0.0.1/24/1"))

        val spec = VpnSpec.fromBinding(
            TunBinding(
                attached = listOf("room-a"),
                rejected = emptyList(),
                addresses = listOf("10.20.0.2/24"),
                routes = listOf("10.20.0.0/24"),
                dns = "100.100.100.101",
            ),
        )
        assertNotNull(spec)
        assertEquals(1, spec!!.addresses.size)
        assertEquals(listOf(InetAddress.getByName("100.100.100.101")), spec.dns)
        assertFalse(spec.toString().contains("10.20.0.2"))
        assertFalse(spec.toString().contains("100.100.100.101"))
        assertNull(
            VpnSpec.fromBinding(
                TunBinding(
                    attached = listOf("room-a"),
                    rejected = emptyList(),
                    addresses = listOf("10.20.0.2/24"),
                    routes = emptyList(),
                    dns = null,
                ),
            ),
        )
    }

    private fun validUrl(base: String, username: String): String {
        val result = ConfigServerEndpoint.build(base, username)
        assertTrue(result is ConfigEndpointResult.Valid)
        return (result as ConfigEndpointResult.Valid).url
    }
}
