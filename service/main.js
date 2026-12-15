"use strict";

var Service = require("webos-service");
require("./service")(new Service(require("./package.json").name));
