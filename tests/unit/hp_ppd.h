/* Le sous-ensemble du PPD de la M12w que le filtre lit, partagé par les tests de ppdmin et de job. */
#ifndef M12W_HP_PPD_H
#define M12W_HP_PPD_H

static const char HP[] =
    "*PPD-Adobe: \"4.3\"\n"
    "*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n"
    "*cupsPJL pjlJamRecovery: \"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n\"\n"
    "*OpenUI *pjlDensity/Print Density: PickOne\n"
    "*OrderDependency: 10 AnySetup *pjlDensity\n"
    "*DefaultpjlDensity: 3\n"
    "*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n*pjlDensity 3/3: \"\"\n*pjlDensity 4/4: \"\"\n*pjlDensity 5/5: \"\"\n"
    "*CloseUI: *pjlDensity\n"
    "*OpenUI *pjlJamRecovery/Jam Recovery: Boolean\n"
    "*DefaultpjlJamRecovery: False\n"
    "*pjlJamRecovery True/Yes: \"\"\n*pjlJamRecovery False/No: \"\"\n"
    "*CloseUI: *pjlJamRecovery\n";

#endif
